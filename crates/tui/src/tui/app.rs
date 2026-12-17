//! Application state for the `DeepSeek` TUI.

use std::borrow::Cow;
use std::cell::RefCell;
use std::collections::{BTreeSet, HashMap, HashSet, VecDeque};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant};

use chrono::{DateTime, Utc};
use ratatui::layout::Rect;
use ratatui::style::Color;
use serde_json::Value;

use codewhale_config::{AppMode, ProviderChain, route::RouteLimits};
use codewhale_core::ContextReference;
use codewhale_execpolicy::ApprovalMode;

use crate::tui::active_cell::ActiveCell;
use crate::tui::clipboard::ClipboardHandler;
use crate::tui::history::{
    HistoryCell, TranscriptActionOwner, TranscriptFold, TranscriptRenderOptions,
};
use crate::tui::hotbar::HotbarActionRegistry;
use crate::tui::motion::MotionPolicy;
use crate::tui::selection::{SelectionAutoscroll, TranscriptSelection};
use crate::tui::shell_key_routing::Focus;
use crate::tui::transcript::TranscriptViewCache;
use crate::tui::views::{ModalKind, ViewStack};
use codewhale_config::ProviderKind;
use codewhale_config::descriptors::defaults::DEFAULT_TEXT_MODEL;
use codewhale_config::hooks::HookEvent;
use codewhale_config::pricing::CostCurrency;
use codewhale_engine::client::{CacheWarmupKey, PromptInspection};
use codewhale_engine::compaction::CompactionConfig;
use codewhale_engine::core::authority::{ModeSessionPrefs, base_policy_for_mode};
use codewhale_engine::core::events::TurnRoute;
use codewhale_engine::hooks::{HookContext, HookExecutor};
use codewhale_engine::pricing::CostEstimate;
use codewhale_engine::provider_readiness::{has_api_key, has_api_key_for};
use codewhale_engine::reasoning_preference::{EffectiveReasoningEffort, ReasoningEffort};
use codewhale_engine::session_manager::{
    SessionContextReference, SessionMetadata, SessionWorkState,
};
use codewhale_engine::tools::plan::{PlanState, SharedPlanState, new_shared_plan_state};
use codewhale_engine::tools::shell::new_shared_shell_manager;
use codewhale_engine::tools::spec::RuntimeToolServices;
use codewhale_engine::tools::subagent::{AgentWorkerStatus, SubAgentResult};
use codewhale_engine::tools::todo::{SharedTodoList, TodoList, new_shared_todo_list};
use codewhale_localization::{Locale, MessageId, resolve_locale, tr};
use codewhale_models::{ContentBlock, Message, SystemPrompt, Tool, Usage};
use codewhale_palette::{self as palette, UiTheme};
use codewhale_runtime::artifacts::ArtifactRecord;
use codewhale_runtime::config::{ApprovalPolicyControl, Config};
use codewhale_runtime::settings::{InlineDiffMode, Settings};
use codewhale_tui_kit::paste_burst::{FlushResult, PasteBurst};
use codewhale_tui_kit::scrolling::{MouseScrollState, TranscriptLineMeta, TranscriptScroll};
use codewhale_tui_kit::streaming::StreamingState;

mod composer;
mod init;
mod status;
mod types;

pub use composer::ComposerHistorySearch;
pub(crate) use composer::{InputHistoryDraft, char_count};
#[cfg(test)]
pub(crate) use composer::{
    MAX_SUBMITTED_INPUT_CHARS, next_grapheme_boundary, prev_grapheme_boundary,
};
pub(crate) use status::StatusToastKind;
pub use status::{StatusToast, StatusToastLevel, WorkProjectionPublish};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum RedactionGateNotice {
    EnterGuidance,
    WriteFailure,
}
pub use types::{
    AppAction, AppModeUi, AutomationAction, ComposerDensity, ComposerSubmitAction,
    ComposerSubmitChord, DialStep, InflightSteer, InitialInput, McpUiAction, QueuedMessage,
    SettingSelection, ShellJobAction, SubmitDisposition, TaskPanelEntry, TaskPanelEntryKind,
    ToolCollapseMode, ToolDetailRecord, TranscriptSpacing, TuiOptions, VimMode,
};
pub(crate) use types::{
    CacheReplayTarget, GoalControlIntent, PendingGoalControl, UnansweredSubmission,
};

const ACCOUNT_PREFERENCES_NOTICE: &str = "account-preferences-notice";
const AGENT_APPROVED_PLUGINS_NOTICE: &str = "agent-approved-plugins-notice";

fn account_sign_in_marker(profile: Option<&str>) -> String {
    use sha2::{Digest, Sha256};
    let api_base = codewhale_engine::profile_constitution::runtime_account_api_base();
    let session = codewhale_secrets::account::AccountSessionStore::new(
        codewhale_secrets::Secrets::file_backed_read_only(),
        profile,
        &api_base,
    )
    .runtime_info_at(Utc::now())
    .ok()
    .and_then(|info| info.session_id)
    .unwrap_or_default();
    Sha256::digest(session.as_bytes())
        .iter()
        .take(8)
        .map(|byte| format!("{byte:02x}"))
        .collect()
}

// === Types ===

/// One login owns one mailbox. A cancelled task can only write its abandoned
/// mailbox, so a late result cannot complete or clear a later login.
pub(crate) struct PendingMcpLogin {
    pub server: String,
    pub cancel: tokio_util::sync::CancellationToken,
    pub progress: std::sync::Arc<std::sync::Mutex<Option<McpLoginProgress>>>,
}

pub(crate) enum McpLoginProgress {
    AuthorizationUrl(String),
    Finished(Result<(), String>),
}

/// One `/mcp retry <name>` in flight. The retry runs as an engine op from a
/// background task, so a running turn queues it in the engine mailbox instead
/// of parking the UI loop (#6159) or asking the person to press it again; the
/// outcome lands in `result` and `poll_mcp_retries` reports it.
pub(crate) struct PendingMcpRetry {
    pub server: String,
    /// A turn owned the engine when the retry was requested, so it waits for
    /// that turn to finish before it connects.
    pub queued: bool,
    pub result: std::sync::Arc<
        std::sync::Mutex<Option<Result<codewhale_engine::core::ops::McpManagerUpdate, String>>>,
    >,
}

impl Drop for PendingMcpLogin {
    fn drop(&mut self) {
        self.cancel.cancel();
    }
}

/// Lifecycle identity retained until the matching `TurnComplete` arrives.
///
/// This survives local cancellation clearing the visible runtime status, so
/// observer records still carry a stable id, start time, and effective route.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ActiveTurnMetadata {
    pub turn_id: String,
    pub created_at: DateTime<Utc>,
    pub route: Option<TurnRoute>,
    /// Auto decision metadata captured with this exact authoritative route.
    pub auto_route_receipt: Option<codewhale_engine::model_routing::AutoRouteReceipt>,
    /// Non-secret proof of the exact endpoint + credential this turn launched
    /// against, adopted at `TurnStarted` from the engine's route receipt — not
    /// re-resolved from mutable config. Only populated for routes that can
    /// produce a follow-up prompt suggestion; see
    /// [`crate::tui::prompt_suggestion::capture_route_authority`].
    pub suggestion_authority: Option<crate::tui::prompt_suggestion::SuggestionRouteAuthority>,
}

/// Identity of the compaction pass currently rewriting session context.
///
/// The event id prevents a delayed terminal event from clearing a newer pass,
/// while `auto` selects the truthful live label in the phase strip.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct ActiveCompaction {
    pub(crate) id: String,
    pub(crate) auto: bool,
}

/// Per-message context estimates used by the render-time context meter.
/// Messages are append-only in the steady state; only the streaming tail is
/// mutable, so the tail is refreshed while older entries remain cached.
#[derive(Debug, Default)]
pub(crate) struct ContextTokenCache {
    pub(crate) message_tokens: Vec<usize>,
}

#[derive(Debug, Clone)]
pub(crate) struct AutoRouteBudget {
    pub provider: ProviderKind,
    pub provider_identity: String,
    pub model: String,
    pub limits: Option<RouteLimits>,
    pub window: codewhale_engine::route_runtime::ContextWindowResolution,
    pub restored: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct CompletedAssistantOutputReceipt {
    history_index: usize,
    text: String,
}

impl ContextTokenCache {
    pub(crate) fn clear(&mut self) {
        self.message_tokens.clear();
    }
}

/// State machine for onboarding new users: one decision per screen, and
/// only the decisions this install genuinely needs (#3938).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum OnboardingState {
    Welcome,
    /// Pick the UI locale — shown only when it cannot be confidently
    /// inferred from settings or `LC_ALL` / `LANG` (#566). Explicit picks
    /// land in the persisted settings.toml via `Settings::set("locale", …)`.
    Language,
    /// Choose a provider/model route — shown only when no usable local,
    /// authenticated, or BYOK route is configured. The canonical provider
    /// picker modal carries the choice itself.
    Provider,
    /// Trust the workspace — shown only when a trust decision is required.
    TrustDirectory,
    /// "You're ready." Enter opens the real composer pre-seeded with a
    /// first task for this folder. Never an educational surface.
    Ready,
    None,
}

/// Pick the session's primary skills dir. A workspace directory is chosen only
/// when the workspace-trust gate admits it; an untrusted repository falls back
/// to the global dir so its skills neither load nor become the install target.
pub(crate) fn resolve_skills_dir(
    workspace: &Path,
    global_skills_dir: &Path,
    config: &Config,
) -> PathBuf {
    let admitted =
        |dir: &Path| codewhale_skills::skills_dir_allowed_by_workspace_trust(workspace, dir);
    if config.skills_config().scan_codewhale_only() {
        if config.skills_dir.is_some() {
            return global_skills_dir.to_path_buf();
        }
        if let Some(codewhale_skills_dir) =
            codewhale_skills::codewhale_workspace_skills_dir(workspace)
            && admitted(&codewhale_skills_dir)
        {
            return codewhale_skills_dir;
        }
        return global_skills_dir.to_path_buf();
    }

    for local_skills_dir in [
        workspace.join(".codewhale/skills"),
        workspace.join(".agents/skills"),
        workspace.join(".claude/skills"),
        workspace.join(".opencode/skills"),
        workspace.join(".cursor/skills"),
    ] {
        if local_skills_dir.exists() && admitted(&local_skills_dir) {
            return local_skills_dir;
        }
    }

    let flat = workspace.join("skills");
    if config.skills_config().flat_workspace_root() && flat.exists() && admitted(&flat) {
        return flat;
    }
    if global_skills_dir.exists() {
        return global_skills_dir.to_path_buf();
    }
    if config.skills_dir.is_none()
        && let Some(global_agents) = codewhale_skills::agents_global_skills_dir()
        && global_agents.exists()
    {
        return global_agents;
    }

    global_skills_dir.to_path_buf()
}

pub(crate) fn looks_like_slash_command_input(input: &str) -> bool {
    let trimmed = input.trim_start();
    // `$skillname` at the start of input is treated like a slash command so the
    // skill-completion menu appears.
    let Some(rest) = trimmed
        .strip_prefix('/')
        .or_else(|| trimmed.strip_prefix('$'))
    else {
        return false;
    };
    if rest.chars().next().is_some_and(|ch| ch.is_whitespace()) {
        return false;
    }
    let Some(command) = rest.split_whitespace().next() else {
        return rest.is_empty();
    };

    !command.contains('/')
}

pub(crate) fn shell_command_from_bang_input(input: &str) -> Result<Option<&str>, &'static str> {
    let Some(rest) = input.trim_start().strip_prefix('!') else {
        return Ok(None);
    };
    let command = rest.trim();
    if command.is_empty() {
        return Err("Usage: ! <shell command>");
    }

    Ok(Some(command))
}

pub(crate) fn is_stop_word(input: &str, stop_words: &[String]) -> Option<String> {
    let trimmed = input.trim();
    let after_prefix = trimmed
        .strip_prefix('+')
        .or_else(|| trimmed.strip_prefix('!'))
        .map_or(trimmed, str::trim_start);
    let word = after_prefix.trim_end_matches(|c: char| c.is_ascii_punctuation());
    if word.is_empty() || word.chars().any(char::is_whitespace) {
        return None;
    }
    let lower = word.to_ascii_lowercase();
    stop_words
        .iter()
        .find(|stop_word| stop_word.to_ascii_lowercase() == lower)
        .cloned()
}

fn initial_onboarding_state(
    skip_onboarding: bool,
    _was_onboarded: bool,
    _needs_language: bool,
    needs_api_key: bool,
    needs_workspace_trust: bool,
) -> OnboardingState {
    if skip_onboarding || needs_api_key {
        return OnboardingState::None;
    }

    if needs_workspace_trust {
        OnboardingState::TrustDirectory
    } else {
        OnboardingState::None
    }
}

fn onboarding_is_workspace_trust_gate(
    skip_onboarding: bool,
    _was_onboarded: bool,
    needs_api_key: bool,
    needs_workspace_trust: bool,
) -> bool {
    !skip_onboarding && !needs_api_key && needs_workspace_trust
}

/// Resolve the launch onboarding state and the missing-key-recovery flag in one
/// place. When the active xAI OAuth credential is missing (`xai_oauth_needs_reauth`),
/// the user already chose xAI and only needs to re-authenticate it — so the
/// generic provider picker must NOT reopen (returns `OnboardingState::None` and
/// `missing_key_recovery = false`); the caller surfaces a re-auth message (#5032).
fn launch_onboarding_decision(
    skip_onboarding: bool,
    was_onboarded: bool,
    needs_language: bool,
    needs_api_key: bool,
    needs_workspace_trust: bool,
    xai_oauth_needs_reauth: bool,
) -> (OnboardingState, bool) {
    let onboarding = if xai_oauth_needs_reauth {
        OnboardingState::None
    } else {
        initial_onboarding_state(
            skip_onboarding,
            was_onboarded,
            needs_language,
            needs_api_key,
            needs_workspace_trust,
        )
    };
    // A launch with no usable key opens the composer. The provider picker
    // opens when the first message is sent (`keep_unsent_message_for_connect`),
    // and Esc there returns to the composer. An explicitly configured route is
    // focused even on first run (see `onboarding_recovers_configured_route`).
    let missing_key_recovery = !skip_onboarding && needs_api_key && !xai_oauth_needs_reauth;
    (onboarding, missing_key_recovery)
}

/// One row in the per-turn cache-telemetry ring (`/cache` debug surface, #263).
#[derive(Debug, Clone)]
pub struct TurnCacheRecord {
    /// API provider used for the turn. This is recorded so cache misses can be
    /// correlated with provider/model route changes.
    pub provider: Option<ProviderKind>,
    /// Exact non-secret configured route key. This distinguishes named custom
    /// providers which all share [`ProviderKind::Custom`].
    pub provider_identity: Option<String>,
    /// Concrete model used for the turn. For auto-model turns this is the
    /// routed model, not the literal `auto` setting.
    pub model: Option<String>,
    /// Whether the route came from the auto-model selector.
    pub auto_model: bool,
    /// Provider-reported total input tokens for the turn (cache-hit +
    ///   cache-miss + uncategorized). Useful for sanity-checking that hits +
    ///   misses sum back to roughly the prompt size.
    pub input_tokens: u32,
    /// Provider-reported output tokens.
    pub output_tokens: u32,
    /// `prompt_cache_hit_tokens` from DeepSeek's usage payload. `None` when
    ///   the model in use does not report cache telemetry (see
    ///   `Capabilities::cache_telemetry_supported`).
    pub cache_hit_tokens: Option<u32>,
    /// `prompt_cache_miss_tokens`. `None` when the provider did not report it
    ///   — in that case the `/cache` formatter infers the miss as
    ///   `input_tokens − cache_hit_tokens`.
    pub cache_miss_tokens: Option<u32>,
    /// Cache-creation tokens (`cache_creation_input_tokens` on Anthropic-style
    ///   payloads). Billed at a premium where the provider publishes one, so
    ///   they are recorded as their own class rather than folded into misses.
    pub cache_write_tokens: Option<u32>,
    /// Reasoning tokens the provider reported. **Informational only**: every
    ///   provider counts these inside `output_tokens`, so they are never added
    ///   to billable output.
    pub reasoning_tokens: Option<u32>,
    /// The turn's cost with its provenance and per-class completeness, taken
    ///   from the same call that fed the session total. `None` for records made
    ///   without route provenance (legacy rows, synthetic test rows).
    pub cost_audit: Option<codewhale_engine::pricing::TurnCostAudit>,
    /// Approximate tokens spent re-sending prior `reasoning_content` on
    ///   V4-thinking tool-calling turns (chars/3 heuristic). Helps separate
    ///   cache misses caused by reasoning-replay churn from misses caused by
    ///   real prefix instability.
    pub reasoning_replay_tokens: Option<u32>,
    /// Local timestamp the turn telemetry was recorded.
    pub recorded_at: Instant,
}

/// Browsing context captured when the `/model` picker is dismissed (#4109).
/// Plain data so `App` does not depend on the picker's internal view enum.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ModelPickerMemory {
    /// True when the user left the picker in the full-catalog view
    /// (`A` toggle), false for the configured-only default view.
    ///
    /// Kept for backward compatibility with older dismiss events; prefer
    /// [`Self::view`] when present (#4115).
    pub catalog_view: bool,
    /// Named catalog view left open (`configured` / `catalog` / `recent` /
    /// `coding` / `cheap` / `long_context`). When `None`, [`Self::catalog_view`]
    /// is the fallback.
    pub view: Option<String>,
    /// Model row id highlighted at dismissal, if it was a real row.
    pub selected_row_id: Option<String>,
}

/// Browsing context captured when the `/provider` picker is dismissed.
/// Mirrors [`ModelPickerMemory`] so reopen restores view + highlight.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProviderPickerMemory {
    /// True when the user left the picker in the full-catalog view
    /// (`A` toggle), false for the configured-only default view.
    pub catalog_view: bool,
    /// Provider id highlighted at dismissal, if it was a real row.
    pub selected_provider_id: Option<String>,
}

/// Bounded status vocabulary for the per-agent current-activity projection.
///
/// This is presentation state derived from structured worker/mailbox events;
/// renderers map these variants to labels but never infer them from strings.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AgentCurrentActivityStatus {
    Queued,
    Starting,
    Running,
    ModelWait,
    RunningTool,
    Waiting,
    /// Settled because the parent's turn ended before this child did, not
    /// because it asked anyone anything (#5906).
    ///
    /// The runtime parks such a child with a `needs_input` note that reads
    /// like a question, so every surface used to render it as
    /// `waiting for input` — indistinguishable from a child a user can
    /// actually answer. It is its own state here because the recovery is
    /// different: nobody will answer it, and it is continued through
    /// `resume_from` (a *new* agent) or dismissed with `cancel`.
    Parked,
    Done,
    Failed,
    Canceled,
    Interrupted,
}

impl From<AgentWorkerStatus> for AgentCurrentActivityStatus {
    /// Never yields [`Self::Parked`]: the worker status vocabulary cannot
    /// express it (a parked child reports `WaitingForUser` /`Interrupted`
    /// like any other settled one). Parked is derived from the checkpoint
    /// flag by `crate::tui::subagent_routing::subagent_is_parked` and layered
    /// over this mapping there — the one place that distinction is made.
    fn from(status: AgentWorkerStatus) -> Self {
        match status {
            AgentWorkerStatus::Queued => Self::Queued,
            AgentWorkerStatus::Starting => Self::Starting,
            AgentWorkerStatus::Running => Self::Running,
            AgentWorkerStatus::WaitingForUser => Self::Waiting,
            AgentWorkerStatus::ModelWait => Self::ModelWait,
            AgentWorkerStatus::RunningTool => Self::RunningTool,
            AgentWorkerStatus::Completed => Self::Done,
            AgentWorkerStatus::Failed => Self::Failed,
            AgentWorkerStatus::Cancelled => Self::Canceled,
            AgentWorkerStatus::Interrupted => Self::Interrupted,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AgentCurrentActivity {
    pub status: AgentCurrentActivityStatus,
    /// Safe bounded context, never a raw child transcript or tool result.
    pub detail: Option<String>,
    /// Safe display name for the one tool currently executing.
    pub current_tool: Option<String>,
    pub step: Option<u32>,
}

impl AgentCurrentActivity {
    #[must_use]
    pub fn bounded(
        status: AgentCurrentActivityStatus,
        detail: Option<String>,
        current_tool: Option<String>,
        step: Option<u32>,
    ) -> Self {
        fn bounded_nonempty(value: Option<String>) -> Option<String> {
            value
                .map(|value| bound_agent_activity_text(&value))
                .filter(|value| !value.trim().is_empty())
        }

        Self {
            status,
            detail: bounded_nonempty(detail),
            current_tool: bounded_nonempty(current_tool),
            step,
        }
    }
}

/// Convert untrusted child-agent text into a compact UI-safe projection.
/// Full transcript artifacts remain the source of truth; only summaries that
/// can enter the parent transcript/sidebar pass through this seam.
pub(crate) fn bound_agent_activity_text(value: &str) -> String {
    let mut visible = String::with_capacity(value.len());
    codewhale_sanitize::sanitize::strip_ansi_into(value, &mut visible);
    let redacted = codewhale_config::persistence::redact_secrets(&visible);
    codewhale_app_server::exec_agent::summarize_tool_output(&redacted)
}

/// One bounded, structured tool outcome for the Agent Details projection.
///
/// This is populated only from `ToolCallCompleted` mailbox envelopes. It is
/// deliberately not inferred from free-form progress text.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AgentRecentAction {
    pub tool: String,
    pub step: u32,
    pub ok: bool,
}

impl AgentRecentAction {
    #[must_use]
    pub fn bounded(tool: &str, step: u32, ok: bool) -> Self {
        Self {
            tool: bound_agent_activity_text(tool),
            step,
            ok,
        }
    }
}

pub(crate) const MAX_AGENT_RECENT_ACTIONS: usize = 3;

/// Most blocked-transition task rows named before the rest are summarized;
/// an error message must not become a screenful.
const MAX_TRANSITION_BLOCKER_TASKS: usize = 5;

/// Display columns one blocked-transition task row may occupy. The row is
/// rendered as a transcript Note, whose content width in an 80-column
/// terminal is 74; a wider row wraps into the message and strands its own
/// continuation lines.
const TRANSITION_BLOCKER_LINE_WIDTH: usize = 74;

/// Floor for the summary budget when the other columns are unusually wide;
/// below this a row names an id and nothing useful about it.
const MIN_TRANSITION_BLOCKER_SUMMARY_WIDTH: usize = 16;

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct AgentProgressMeta {
    pub parent_run_id: Option<String>,
    pub spawn_depth: u32,
    /// Structured, bounded answer to "what is this agent doing now?".
    pub current_activity: Option<AgentCurrentActivity>,
    /// Last tool observed running for this child. Cleared by the matching
    /// completion envelope so Work never presents a settled tool as live.
    pub current_tool: Option<String>,
    /// Successful file mutations observed for this child in this session.
    pub files_touched: u32,
    /// At most three tool outcomes observed through structured lifecycle
    /// envelopes, oldest to newest.
    pub recent_actions: VecDeque<AgentRecentAction>,
    /// Effective route facts observed from the child's installed spawn route
    /// or a later provider usage envelope. The launch event carries the exact
    /// model frozen into the child runtime; usage may confirm it while also
    /// supplying provider identity.
    pub resolved_provider: Option<String>,
    pub resolved_model: Option<String>,
    /// Tokens this child has *used* (input + output), accumulated across its
    /// own usage envelopes — the same total the worker budget tracks.
    /// `None` until the provider actually reports usage: a sub-agent whose
    /// spend is unknown renders no token figure at all rather than a
    /// fabricated `0`.
    pub received_tokens: Option<u64>,
    pub received_usage_sources: HashMap<String, u64>,
    /// Unsettled items on this child's own To-do list, from the latest
    /// `WorkState` envelope. `None` until a real list is published — the
    /// strip never invents a `0 left` chip for agents with no checklist.
    pub todos_remaining: Option<u32>,
    /// The engine's name for this agent from its spawn or completion event
    /// (`subagent_display_name`), used until a manager snapshot arrives.
    pub display_name: Option<String>,
    /// When the TUI last received any mailbox envelope from this child. The
    /// manager's `idle_ms` is only as fresh as the last `AgentList` snapshot,
    /// and ordinary progress does not refresh that snapshot, so the quiet
    /// readout caps the engine's clock with this one.
    pub last_progress_at: Option<Instant>,
    pub started_at: Option<Instant>,
}

/// Per-turn LSP repair-loop summary for the Turn Inspector (#4107).
/// Observable state only — no raw diagnostic text or prompt internals.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LspRepairState {
    pub diagnostics_found: usize,
    pub files_touched: usize,
    pub injected: bool,
    pub repair_attempted: bool,
    /// "resolved" | "still_failing" | "unknown" | "unavailable"
    pub latest: &'static str,
}

impl Default for LspRepairState {
    fn default() -> Self {
        Self {
            diagnostics_found: 0,
            files_touched: 0,
            injected: false,
            repair_attempted: false,
            latest: "unavailable",
        }
    }
}

/// One recent session for the startup card's recent-work list (PRD 4.1).
/// Loaded once with the launch state — never on the render path — and
/// refreshed whenever the card is restored after a picker closes.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LaunchRecentSession {
    pub id: String,
    pub title: String,
    pub updated_at: DateTime<Utc>,
    pub message_count: usize,
    pub interrupted: bool,
}

/// Identity of one interactive row on the startup card. The card's rows are
/// a single ordered list — the prominent new-session entry first, then
/// recent work, then the see-all overflow — so keyboard, mouse, and paint
/// share one indexing through
/// [`crate::tui::underwater::launch_card_rows`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum LaunchRowId {
    ConnectModel,
    /// An unanswered `request_user_input` question. Its card can sit behind
    /// another view or be gone from the stack while the engine still waits,
    /// so the card's rows are the way back to it.
    AnswerQuestion,
    NewSession,
    ReturnToSession,
    Recent(String),
    SeeAll,
    ShowRecent,
    /// Open the MCP manager from the status summary, including healthy servers.
    McpManager,
    Skills,
}

/// How many recent sessions the startup card lists inline before the
/// see-all overflow opens the full picker.
pub(crate) const LAUNCH_RECENT_INLINE_LIMIT: usize = 5;

/// Pre-session launch menu state for the underwater shell.
///
/// This is deliberately separate from onboarding and from the post-launch
/// empty session. It selects a fresh session or recent work before the
/// transcript and composer become active.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LaunchState {
    pub visible: bool,
    /// Home temporarily covers the current conversation; it does not own a session.
    pub return_to_session: bool,
    pub status: Option<String>,
    /// Canonical workspace this launch state is scoped to. Recent work is
    /// the workspace's own sessions (archived and empty auto-created ones
    /// excluded, like the resume picker); the row hitboxes below are
    /// refreshed with it.
    pub workspace: PathBuf,
    /// Recent workspace sessions, most recent first, capped at
    /// [`LAUNCH_RECENT_INLINE_LIMIT`].
    pub recent: Vec<LaunchRecentSession>,
    /// All workspace sessions behind the inline list; when this exceeds
    /// `recent.len()` the card paints the see-all overflow row.
    pub total_workspace_sessions: usize,
    /// Whether this workspace has any sessions at all — including the
    /// empty auto-created shells `recent` deliberately drops. The card
    /// must not say "no recent sessions yet" while `/resume` lists them;
    /// when they exist it shows the see-all row instead of the lie.
    pub has_scoped_sessions: bool,
    pub recent_expanded: bool,
    /// Whether launch keys type into the pre-session composer. The composer
    /// is the launch screen's one focus owner, so this is `true` from first
    /// paint. The composer itself is the session `App`'s own
    /// `ComposerState` — this flag only decides where keystrokes go.
    pub composer_focus: bool,
    /// Clickable rects for the card's rows from the most recent launch
    /// render, in the same order as
    /// [`crate::tui::underwater::launch_card_rows`].
    pub row_hitboxes: Vec<(LaunchRowId, Rect)>,
    /// Card row under the pointer, if any (index into `row_hitboxes`).
    /// Painted with the shared selected-row treatment so every clickable
    /// element responds visibly on hover.
    pub hovered_row: Option<usize>,
    /// The launch card's highlighted row (index into the rows the card
    /// paints). `None` until the user arrows onto the list: nothing is
    /// pre-selected, so a reflexive Enter at launch does nothing rather
    /// than starting or resuming a session by accident (founder live-test,
    /// 2026-09-02). Esc clears it again.
    pub menu_selected: Option<usize>,
    /// Ambient-clock millisecond reading when the card began dissolving, if
    /// it has. The first keystroke or a launched command dissolves the card
    /// (founder decision, 2026-09-02).
    pub dissolve_started_ms: Option<u128>,
    /// One bounded reveal of the canonical mark, anchored at first paint.
    /// Kept when the launcher is revisited so it never replays on navigation.
    pub mark_reveal_started_at: Option<Instant>,
    /// Claude Code config was detected on this host (probed once at
    /// construction); drives the launch card's migration notice line.
    pub claude_code_detected: bool,
    pub whats_new: Option<crate::whats_new::WhatsNewNotice>,
}

/// The launch card's dissolve motion budget. One bounded motion; reduced
/// motion dissolves instantly (same drawing at its endpoint).
pub(crate) const LAUNCH_CARD_DISSOLVE_MS: u128 = 240;

/// Load the startup card's recent-work list: the workspace's own sessions,
/// most recent first (`list_sessions` already sorts that way), skipping
/// archived sessions and — unlike the resume picker, which lists them —
/// empty auto-created shells. Returns the inline-capped list, the total
/// behind it for the see-all overflow, and whether any scoped sessions
/// exist at all so the card never claims "no recent sessions" while
/// `/resume` has some.
fn load_launch_recent(workspace: &std::path::Path) -> (Vec<LaunchRecentSession>, usize, bool) {
    let manager = codewhale_engine::session_manager::SessionManager::default_location().ok();
    let sessions = manager
        .as_ref()
        .map(|manager| manager.list_sessions_lenient())
        .unwrap_or_default();
    let any_scoped = sessions.iter().any(|session| {
        !session.archived
            && codewhale_engine::session_manager::workspace_scope_matches(
                &session.workspace,
                workspace,
            )
    });
    let mut scoped: Vec<LaunchRecentSession> = sessions
        .into_iter()
        .filter(|session| {
            !session.archived
                && !codewhale_engine::session_manager::is_empty_auto_created_session(session)
                && codewhale_engine::session_manager::workspace_scope_matches(
                    &session.workspace,
                    workspace,
                )
        })
        .map(|session| LaunchRecentSession {
            interrupted: false,
            id: session.id,
            title: session.title,
            updated_at: session.updated_at,
            message_count: session.message_count,
        })
        .collect();
    let total = scoped.len();
    scoped.truncate(LAUNCH_RECENT_INLINE_LIMIT);
    if let Some(manager) = manager.as_ref() {
        for session in &mut scoped {
            session.interrupted = manager.session_has_checkpoint(&session.id)
                && manager.session_from_prior_instance(&session.id)
                && !manager.is_session_live_anywhere(&session.id);
        }
    }
    (scoped, total, any_scoped)
}

impl LaunchState {
    #[must_use]
    pub fn new(visible: bool, workspace: &std::path::Path) -> Self {
        let (recent, total_workspace_sessions, has_scoped_sessions) = load_launch_recent(workspace);
        // The migration notice answers a question you have exactly once:
        // "I have Claude Code, what comes over?". It used to key on
        // `~/.claude/projects` alone, so anyone who keeps Claude Code
        // installed saw it on every single launch forever. It now retires as
        // soon as `/import-claude` has been run — that command always writes
        // its report, so the report is the durable receipt that the question
        // has been answered. Two stats at construction, never on the render
        // path.
        let has_claude_code = std::env::var_os("HOME")
            .as_ref()
            .map(|home| {
                std::path::Path::new(home)
                    .join(".claude")
                    .join("projects")
                    .is_dir()
            })
            .unwrap_or(false);
        let import_already_reviewed = codewhale_config::codewhale_home()
            .map(|home| {
                home.join("imports")
                    .join("claude-import-report.md")
                    .exists()
            })
            .unwrap_or(false);
        let claude_code_detected = has_claude_code && !import_already_reviewed;
        Self {
            visible,
            return_to_session: false,
            status: None,
            workspace: workspace.to_path_buf(),
            recent,
            total_workspace_sessions,
            has_scoped_sessions,
            recent_expanded: false,
            composer_focus: true,
            row_hitboxes: Vec::new(),
            hovered_row: None,
            menu_selected: None,
            dissolve_started_ms: None,
            mark_reveal_started_at: None,
            claude_code_detected,
            whats_new: None,
        }
    }

    /// Leave home without resetting the conversation, draft, or reveal clock.
    pub fn dismiss(&mut self) {
        self.dissolve_started_ms = None;
        self.visible = false;
        self.return_to_session = false;
        self.row_hitboxes.clear();
        self.menu_selected = None;
        self.hovered_row = None;
    }

    pub(crate) fn leave_for_new_session(&mut self, now_ms: u128, motion_allowed: bool) {
        let handoff = self.visible && self.dissolve_started_ms.is_none() && motion_allowed;
        self.dismiss();
        if handoff {
            self.dissolve_card(now_ms);
        }
    }

    /// Re-read the recent-work list from disk (same filter as
    /// construction). Called when the card is restored after a picker
    /// closes so a session created or renamed behind the picker shows up.
    pub fn refresh_recent(&mut self) {
        let (recent, total, any_scoped) = load_launch_recent(&self.workspace.clone());
        self.recent = recent;
        self.total_workspace_sessions = total;
        self.has_scoped_sessions = any_scoped;
    }

    pub fn expand_recent(&mut self) {
        self.recent_expanded = true;
        self.menu_selected = None;
        self.hovered_row = None;
    }

    /// Begin the card dissolve once (idempotent). The first keystroke or a
    /// launched command dissolves the launch card.
    pub fn dissolve_card(&mut self, now_ms: u128) {
        if self.dissolve_started_ms.is_none() {
            self.dissolve_started_ms = Some(now_ms);
        }
    }

    /// Bring the card back after a launch flow (the sessions picker) is
    /// left with Esc: every launch path has a way back to the card, so a
    /// dismissed picker never strands the user on an empty stage. The list
    /// comes back with nothing highlighted, and the recent-work list is
    /// re-read so sessions created behind the picker show up.
    pub fn restore_card(&mut self) {
        self.dissolve_started_ms = None;
        self.menu_selected = None;
        self.hovered_row = None;
        self.status = None;
        self.recent_expanded = false;
        self.refresh_recent();
    }

    /// True while the card is still painting — visible and not fully
    /// dissolved. Hitboxes and clicks follow the paint, so a dissolved card
    /// owns no rows.
    #[must_use]
    pub fn card_paintable(&self, now_ms: u128, motion_allowed: bool) -> bool {
        self.visible && self.card_dissolve_progress(now_ms, motion_allowed) < 1.0
    }

    pub(crate) fn session_handoff_active(&self, now_ms: u128, motion_allowed: bool) -> bool {
        !self.visible
            && self.dissolve_started_ms.is_some()
            && self.card_dissolve_progress(now_ms, motion_allowed) < 1.0
    }

    /// How far the card has dissolved, `[0.0 intact ..= 1.0 gone]`. Reduced
    /// motion dissolves instantly: the same drawing at its endpoint.
    #[must_use]
    pub fn card_dissolve_progress(&self, now_ms: u128, motion_allowed: bool) -> f32 {
        match self.dissolve_started_ms {
            None => 0.0,
            Some(_) if !motion_allowed => 1.0,
            Some(started) => {
                let elapsed = now_ms.saturating_sub(started);
                (elapsed as f32 / LAUNCH_CARD_DISSOLVE_MS as f32).clamp(0.0, 1.0)
            }
        }
    }
}

/// Cached @-mention completion results to avoid re-walking the filesystem when
/// the cursor moves inside the same mention token.
#[derive(Debug, Clone)]
pub struct MentionCompletionCache {
    /// Workspace root used for this completion walk.
    pub workspace: PathBuf,
    /// Process cwd captured for cwd-relative completion entries.
    pub cwd: Option<PathBuf>,
    /// The partial text after `@` that triggered this completion.
    pub partial: String,
    /// Candidate limit used for this completion walk.
    pub limit: usize,
    /// Workspace depth limit used for this completion walk. Included so live
    /// config changes invalidate cached popup results.
    pub walk_depth: usize,
    /// Completion behavior used for this walk. Included so live config changes
    /// invalidate cached popup results.
    pub behavior: String,
    /// Whether symlink following was enabled for this completion walk.
    /// Included so live config changes invalidate cached popup results.
    pub follow_links: bool,
    /// Cached completion entries.
    pub entries: Vec<String>,
}

/// Composer input state — grouped fields for the text input area.
pub struct ComposerState {
    /// Current composer text content.
    pub input: String,
    /// Cursor position within `input` (in characters).
    pub cursor_position: usize,
    /// Single-entry kill buffer for emacs-style `Ctrl+K` cut / `Ctrl+Y` yank.
    pub kill_buffer: String,
    pub paste_burst: PasteBurst,
    /// When a large paste is consolidated at submit time, the file @mention
    /// is stored here so it can be appended to the submitted text without
    /// replacing the visible composer content (#3263).
    pub(crate) pending_paste_reference: Option<String>,
    /// When composer content is oversized, the full text is stored here
    /// while `self.input` shows a truncated preview. At submit time the
    /// full text is restored for model submission (#3263).
    pub(crate) oversized_paste_full_text: Option<String>,
    pub input_history: Vec<String>,
    pub draft_history: VecDeque<String>,
    pub clear_undo_buffer: Option<String>,
    pub history_index: Option<usize>,
    pub(crate) history_navigation_draft: Option<InputHistoryDraft>,
    pub composer_history_search: Option<ComposerHistorySearch>,
    pub selected_attachment_index: Option<usize>,
    pub slash_menu_selected: usize,
    pub slash_menu_hidden: bool,
    pub mention_menu_selected: usize,
    pub mention_menu_hidden: bool,
    /// Cached @-mention completions to avoid re-walking the filesystem when
    /// the cursor moves inside the same mention token.
    pub mention_completion_cache: Option<MentionCompletionCache>,
    /// Serialized background discovery and its bounded candidate cache. All
    /// filesystem traversal for composer completions lives behind this owner.
    pub(crate) mention_discovery: crate::tui::mention_completion::MentionDiscovery,
    /// Launch directory captured once so rendering a completion popup never
    /// needs to call `getcwd` on the UI thread.
    pub(crate) mention_cwd: Option<PathBuf>,
    /// Whether vim modal editing is enabled for this composer.
    /// Sourced from `Settings::composer_vim_mode` at startup.
    pub vim_enabled: bool,
    /// Current vim editing mode.  Only meaningful when `vim_enabled` is true.
    pub vim_mode: VimMode,
    /// Pending `d` prefix for the `dd` delete-line operator.  Set when the
    /// user presses `d` in Normal mode; cleared on the next key (either `d`
    /// to complete `dd`, or any other key to cancel).
    pub vim_pending_d: bool,
    /// When set, the cursor is the active end of a text selection and
    /// `selection_anchor` is the fixed end.  Both are char-indexed.
    /// `None` means no selection is active.
    pub selection_anchor: Option<usize>,
    /// The first character typed into this composer line was `/` (#5925).
    ///
    /// A line that began as a command stays a command until Enter: if the
    /// leading `/` is gone at submit time and no edit removed it, bytes were
    /// lost between the terminal and the composer, and the line must not be
    /// re-interpreted as a prose prompt for the model. Composer edits
    /// re-derive the claim through
    /// [`ComposerState::resync_command_line_claim`]; `clear_input` drops it.
    pub(crate) line_began_with_slash: bool,
    /// Startup consumed bytes it could not replay, so the shell cannot prove
    /// it saw the whole line (#5925). Set once from the startup input
    /// receipt; cleared by the first submit it holds.
    pub(crate) startup_input_unproven: bool,
}

impl Default for ComposerState {
    fn default() -> Self {
        Self {
            input: String::new(),
            cursor_position: 0,
            kill_buffer: String::new(),
            paste_burst: PasteBurst::default(),
            pending_paste_reference: None,
            oversized_paste_full_text: None,
            input_history: Vec::new(),
            draft_history: VecDeque::new(),
            clear_undo_buffer: None,
            history_index: None,
            history_navigation_draft: None,
            composer_history_search: None,
            selected_attachment_index: None,
            slash_menu_selected: 0,
            slash_menu_hidden: false,
            mention_menu_selected: 0,
            mention_menu_hidden: false,
            mention_completion_cache: None,
            mention_discovery: crate::tui::mention_completion::MentionDiscovery::default(),
            mention_cwd: std::env::current_dir().ok(),
            vim_enabled: false,
            vim_mode: VimMode::Normal,
            vim_pending_d: false,
            selection_anchor: None,
            line_began_with_slash: false,
            startup_input_unproven: false,
        }
    }
}

/// Viewport/scroll state — fields related to transcript scrolling and caching.
pub struct ViewportState {
    pub(crate) working_glow_visible: bool,
    pub(crate) activity_sweep_visible: bool,
    pub(crate) settle_flash_visible: bool,
    pub(crate) detected_background: Option<ratatui::style::Color>,
    /// Per-draw copy of the owning backend's negotiated capability facts.
    /// Unavailable outside a backend draw; never redetect or infer depth.
    pub(crate) ocean_caps: Option<codewhale_ratatui::Caps>,
    /// Explicit semantic grounds projected by the current transcript painter.
    /// Like hitboxes, cleared/rebuilt each frame, never persisted authority.
    pub(crate) ocean_semantic_surfaces: Vec<Rect>,
    pub transcript_scroll: TranscriptScroll,
    pub pending_scroll_delta: i32,
    /// Applied inside the next synchronized frame, including resize clears.
    pub(crate) pending_terminal_size: Option<ratatui::layout::Size>,
    pub mouse_scroll: MouseScrollState,
    pub transcript_cache: TranscriptViewCache,
    pub transcript_selection: TranscriptSelection,
    pub selection_autoscroll: Option<SelectionAutoscroll>,
    pub transcript_scrollbar_dragging: bool,
    /// Copy transcript drag selections as Markdown source (see
    /// `TuiConfig::selection_copy_markdown`). Resolved from config at startup;
    /// defaults to on.
    pub selection_copy_markdown: bool,
    pub last_transcript_area: Option<Rect>,
    pub last_composer_area: Option<Rect>,
    /// Selectable targets from the latest painted frame. Cleared before every
    /// render so resized or hidden controls can never swallow a click.
    pub interaction_targets: crate::tui::tideline::InteractionRegistry,
    /// Last left-click trace over the composer, for double/triple-click
    /// word/line selection (crossterm does not decode click counts).
    pub composer_click_trace: Option<crate::tui::mouse_ui::ComposerClickTrace>,
    pub transcript_click_trace: Option<crate::tui::mouse_ui::ComposerClickTrace>,
    /// Painted band occupied by the active approval or question sheet. Stored
    /// so wheel routing can prefer the prompt over side surfaces underneath it.
    pub last_prompt_area: Option<Rect>,
    /// The workbar's painted rows under the posture bar; a click there opens
    /// `/workflows`.
    pub last_workbar_area: Option<Rect>,
    /// Info-line segment rects (Tideline shell, spec §6), recorded at render so
    /// hover and — in a follow-up slice — click routing can hit-test the
    /// painted cells. Mirrors the workflow-panel cancel-area storage pattern.
    pub last_infoline_hitboxes: Vec<crate::tui::infoline::InfoLineHitbox>,
    /// Live plugin CTA row above the composer, plus review/dismiss hitboxes.
    pub last_plugin_cta_area: Option<Rect>,
    pub last_plugin_cta_review_area: Option<Rect>,
    pub last_plugin_cta_dismiss_area: Option<Rect>,
    pub last_transcript_top: usize,
    pub last_transcript_visible: usize,
    pub last_transcript_total: usize,
    pub last_transcript_padding_top: usize,
    pub jump_to_latest_button_area: Option<Rect>,
    /// Painted rect of the pinned user-prompt header above the transcript,
    /// when one is shown and mouse capture is on. A left click there jumps
    /// the viewport to the message named by `pinned_prompt_message`.
    pub pinned_prompt_area: Option<Rect>,
    /// Original history index of the user message the pinned header
    /// describes; the click target for `pinned_prompt_area`. Stored as a
    /// message identity, not a line offset, because line offsets are
    /// frame-bound and a rewrite between paint and click would otherwise
    /// land the jump on whatever now sits at the stale offset.
    pub pinned_prompt_message: Option<usize>,
    /// Inner content rect of the composer (excluding border/padding),
    /// stored at render time for mouse coordinate mapping.
    pub last_composer_content: Option<Rect>,
    /// Number of rendered text lines scrolled off the top of the composer,
    /// stored at render time for mouse coordinate mapping.
    pub last_composer_scroll_offset: usize,
    /// Vertical padding above the first text line in the composer,
    /// stored at render time for mouse coordinate mapping.
    pub last_composer_top_padding: usize,
    /// Slash-autocomplete rows painted inside the composer on the latest
    /// frame. Cleared and rewritten during `ComposerWidget::render` so a
    /// resized or closed menu cannot swallow a click. Index is the entry
    /// index into the visible slash menu (same as `slash_menu_selected`).
    pub last_slash_menu_hitboxes: RefCell<Vec<(usize, Rect)>>,
}

impl Default for ViewportState {
    fn default() -> Self {
        Self {
            working_glow_visible: false,
            activity_sweep_visible: false,
            settle_flash_visible: false,
            detected_background: None,
            ocean_caps: None,
            ocean_semantic_surfaces: Vec::new(),
            transcript_scroll: TranscriptScroll::to_bottom(),
            pending_scroll_delta: 0,
            pending_terminal_size: None,
            mouse_scroll: MouseScrollState::new(),
            transcript_cache: TranscriptViewCache::new(),
            transcript_selection: TranscriptSelection::default(),
            selection_autoscroll: None,
            transcript_scrollbar_dragging: false,
            selection_copy_markdown: true,
            last_transcript_area: None,
            last_composer_area: None,
            interaction_targets: crate::tui::tideline::InteractionRegistry::default(),
            composer_click_trace: None,
            transcript_click_trace: None,
            last_prompt_area: None,
            last_workbar_area: None,
            last_infoline_hitboxes: Vec::new(),
            last_plugin_cta_area: None,
            last_plugin_cta_review_area: None,
            last_plugin_cta_dismiss_area: None,
            last_transcript_top: 0,
            last_transcript_visible: 0,
            last_transcript_total: 0,
            last_transcript_padding_top: 0,
            jump_to_latest_button_area: None,
            pinned_prompt_area: None,
            pinned_prompt_message: None,
            last_composer_content: None,
            last_composer_scroll_offset: 0,
            last_composer_top_padding: 0,
            last_slash_menu_hitboxes: RefCell::new(Vec::new()),
        }
    }
}

/// Host-side tracking state for the active thread goal. Mirrors the
/// engine's authoritative `SharedGoalState` snapshot (`GoalUpdated`) so the
/// sidebar, top bar, and system prompt all read one truth.
#[derive(Debug, Clone, Default)]
pub struct HostGoalState {
    pub objective: Option<String>,
    pub token_budget: Option<u32>,
    pub tokens_used: u64,
    pub time_used_seconds: u64,
    pub continuation_count: u32,
    /// Why an unfinished goal is paused. Kept separate from the four-state
    /// status so usage, budget, and run-limit stops stay distinguishable.
    pub pause_reason: Option<codewhale_engine::tools::goal::GoalPauseReason>,
    pub started_at: Option<Instant>,
    /// When the goal reached a terminal status (Complete/Blocked).
    /// While `None`, elapsed time keeps growing; once set, the sidebar freezes
    /// the timer at `finished_at - started_at` so completed goals stop ticking.
    pub finished_at: Option<Instant>,
    /// Latest progress the model reported for the active goal. Runtime-only
    /// display state; never persisted and never treated as verified.
    pub progress: Option<codewhale_engine::tools::goal::GoalProgressReport>,
    pub status: codewhale_engine::tools::goal::GoalStatus,
}

/// Session cost and token telemetry state.
#[derive(Debug, Clone)]
pub struct SessionState {
    pub session_cost: f64,
    pub session_cost_cny: f64,
    /// Priced estimate accumulated from the in-flight turn's per-step
    /// `TurnUsage` receipts, so the cost surfaces move while a long agentic
    /// turn is still running. Display-only: cleared at `TurnComplete`, which
    /// re-prices the whole turn's cumulative usage authoritatively into
    /// `session_cost`. Never persisted.
    pub pending_turn_cost: f64,
    pub pending_turn_cost_cny: f64,
    /// Display-only per-step token deltas for the active turn. These are
    /// cleared at `TurnComplete` before authoritative cumulative totals land.
    pub pending_turn_total_tokens: u32,
    pub pending_turn_input_tokens: u32,
    pub pending_turn_output_tokens: u32,
    pub pending_turn_cache_hit_tokens: u32,
    pub pending_turn_cache_miss_tokens: u32,
    pub pending_turn_cache_write_tokens: u32,
    pub subagent_cost: f64,
    pub subagent_cost_cny: f64,
    /// Redacted provider-response identities settled by parent or routed owners.
    /// Membership never adds a child amount; parent usage keeps its own pricing.
    pub subagent_usage_sources: codewhale_engine::cost_status::OrderedFingerprintSet,
    pub pinned_late_usage_sources: HashSet<String>,
    pub accounted_usage_sources:
        std::collections::BTreeMap<String, codewhale_engine::cost_status::UsageSourceContribution>,
    pub displayed_cost_high_water: f64,
    pub displayed_cost_high_water_cny: f64,
    pub last_prompt_tokens: Option<u32>,
    pub last_completion_tokens: Option<u32>,
    pub last_prompt_cache_hit_tokens: Option<u32>,
    pub last_prompt_cache_miss_tokens: Option<u32>,
    pub last_reasoning_replay_tokens: Option<u32>,
    pub total_tokens: u32,
    pub total_conversation_tokens: u32,
    /// Accumulated token breakdown for the session.
    pub total_input_tokens: u32,
    pub total_cache_hit_tokens: u32,
    pub total_cache_miss_tokens: u32,
    /// Cache-creation (cache-write) tokens across the session. Tracked as its
    /// own class because providers that publish a write premium bill it above
    /// the ordinary input rate, so folding it into misses understated spend.
    pub total_cache_write_tokens: u32,
    pub total_output_tokens: u32,
    /// Prompt-cache classes the session's sub-agents and other background
    /// routes reported, from their drained cost batches (#6565). The same
    /// per-runtime-session scope as the parent's totals above. `None` until a
    /// background route reports cache telemetry: absent, never 0%.
    pub subagent_cache_hit_tokens: Option<u64>,
    pub subagent_cache_miss_tokens: Option<u64>,
    pub subagent_cache_write_tokens: Option<u64>,
    /// Turns whose route was money-metered and produced an authoritative
    /// price. These are exactly the turns inside `session_cost`.
    pub cost_priced_turns: u32,
    /// Turns whose route was money-metered — or of unknown billing basis — but
    /// produced no authoritative price, so they are missing from `session_cost`
    /// entirely. `/cost` reports this instead of presenting the subtotal as a
    /// complete figure.
    pub cost_unpriced_turns: u32,
    /// CNY-specific coverage. Most providers publish USD only, so these cannot
    /// share the USD counters without falsely calling a mixed-route CNY subtotal
    /// complete.
    pub cost_cny_priced_turns: u32,
    pub cost_cny_unpriced_turns: u32,
    /// Stable reason labels for the unpriced turns, in sorted order.
    ///
    /// `String` rather than `&'static str` because this state round-trips
    /// through a saved session: a label read back from disk was written by some
    /// build's vocabulary, not necessarily this one's.
    pub cost_unpriced_reasons: BTreeSet<String>,
    pub cost_cny_unpriced_reasons: BTreeSet<String>,
    /// Token classes used on some route this session that carry no published
    /// price. Their turns fail closed rather than under-report.
    pub cost_unpriced_classes: BTreeSet<String>,
    /// Provenance labels of the pricing rows behind the priced turns
    /// (`models_dev_bundled`, `provider_live`, `provider_docs`, …).
    pub cost_pricing_provenances: BTreeSet<String>,
    /// Live-pricing downgrade receipts: a live catalog row that could not be
    /// verified for the endpoint that served a turn, so the bundled snapshot was
    /// used instead of claiming authoritative live provenance.
    pub cost_live_pricing_defects: BTreeSet<String>,
    /// Live-pricing defects for which no bundled row could produce a price.
    pub cost_live_pricing_unusable_defects: BTreeSet<String>,
    /// One redacted receipt per distinct audited route:
    /// provider, configured identity, wire model, billing surface, endpoint
    /// fingerprint, billing mode, currency. Never a URL, credential, or filesystem path.
    pub cost_route_receipts: BTreeSet<String>,
    /// True when the restored session has no coverage state at all.
    ///
    /// Sessions written before coverage was tracked deserialize their new fields
    /// from serde defaults, which look exactly like "0 priced, 0 unpriced" — i.e.
    /// a complete total covering nothing. That reading is false, so the load path
    /// marks the session explicitly unknown and `/cost` says so rather than
    /// presenting fabricated completeness, even for an all-zero record (#4318).
    pub cost_coverage_unknown_legacy: bool,
    pub turn_cache_history: VecDeque<TurnCacheRecord>,
    pub last_cache_inspection: Option<PromptInspection>,
    pub last_warmup_key: Option<CacheWarmupKey>,
    /// Tool catalog from the most recent model request.
    ///
    /// `/cache inspect` uses this to inspect the same tool schema bytes
    /// that were eligible for the provider's prefix cache.
    pub last_tool_catalog: Option<Vec<Tool>>,
    /// Exact tool field captured at the latest model request seam.
    pub last_tool_request_snapshot:
        Option<codewhale_engine::tool_inspection::ToolInspectionSnapshot>,
    /// API base URL used by the most recent model request or cache warmup.
    pub last_base_url: Option<String>,
}

/// Sidebar hover state for mouse tooltip support.
#[derive(Debug, Clone, Default)]
pub struct SidebarHoverState {
    /// Rendered sections with their areas and full-text lines.
    pub sections: Vec<SidebarHoverSection>,
}

#[derive(Debug, Clone, Default)]
pub struct LiveFleetBoardState {
    pub plan: Option<codewhale_engine::tools::subagent::FleetPlan>,
    pub posts: std::collections::VecDeque<codewhale_engine::tools::subagent::FleetBoardPost>,
    pub members: std::collections::BTreeMap<
        String,
        codewhale_engine::tools::subagent::FleetBoardMemberCursor,
    >,
}

impl LiveFleetBoardState {
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.plan.is_none() && self.posts.is_empty() && self.members.is_empty()
    }

    pub fn clear(&mut self) {
        self.plan = None;
        self.posts.clear();
        self.members.clear();
    }

    pub fn apply_post(&mut self, post: codewhale_engine::tools::subagent::FleetBoardPost) {
        if self.posts.iter().any(|existing| existing.seq == post.seq) {
            return;
        }
        if self.posts.len() >= codewhale_engine::tools::subagent::board::MAX_BOARD_POSTS {
            self.posts.pop_front();
        }
        self.posts.push_back(post);
    }

    pub fn apply_plan(&mut self, plan: codewhale_engine::tools::subagent::FleetPlan) {
        self.plan = Some(plan);
    }

    pub fn apply_member(
        &mut self,
        member: codewhale_engine::tools::subagent::FleetBoardMemberCursor,
    ) {
        let key = codewhale_engine::tools::subagent::board::normalize_member_key(&member.name);
        if !key.is_empty() {
            self.members.insert(key, member);
        }
    }
}

/// Per-row metadata for sidebar detail popovers.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SidebarRowAction {
    Command(String),
    /// Select the persistent Agents panel. This is deliberately a navigation
    /// action rather than a modal: the Subagents summary is a group door, so
    /// it should reveal the standing register instead of fabricating a detail
    /// page for the count itself.
    ShowSubagentsPanel,
    /// Open the child's bounded, safe status projection. Exact transcript
    /// evidence is a separate explicit action (#2889).
    OpenAgentDetail {
        agent_id: String,
    },
    /// Open the child's artifact-first exact transcript. This is separate
    /// from the safe default details projection (#2889).
    OpenAgentTranscript {
        agent_id: String,
    },
    CancelAgent {
        agent_id: String,
    },
    /// Open the Work Graph inspector in the shared pager. Any lifecycle stop
    /// action is carried into that inspector instead of consuming row width.
    InspectWork {
        title: String,
        body: String,
        stop_action: Option<Box<SidebarRowAction>>,
    },
}

/// Per-row metadata for sidebar detail popovers.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SidebarHoverRow {
    /// Absolute row position in the terminal.
    pub row_y: u16,
    /// Text shown in the compact sidebar row.
    pub display_text: String,
    /// Full untruncated text for the popover.
    pub full_text: String,
    /// Optional additional detail line.
    pub detail: Option<String>,
    /// Whether the compact row lost information.
    pub is_truncated: bool,
    /// Slash command to execute when this row is clicked (#3028).
    /// `shell_*` job ids route through `/jobs` (e.g. `/jobs cancel
    /// shell_abc123`); task-manager ids route through `/task` (e.g.
    /// `/task show task_abc123`).
    pub click_action: Option<SidebarRowAction>,
    /// Optional narrower stop target for rows that show an inline `[x]`.
    pub stop_action: Option<SidebarRowAction>,
    pub stop_zone_start_col: Option<u16>,
    pub stop_zone_end_col: Option<u16>,
}

/// Per-section metadata for sidebar hover detection.
#[derive(Debug, Clone)]
pub struct SidebarHoverSection {
    /// Content area within the section (inside border + padding).
    pub content_area: Rect,
    /// Full original text for each content line rendered.
    pub lines: Vec<String>,
    /// Per-row metadata for rich hover popovers.
    pub rows: Vec<SidebarHoverRow>,
}

impl Default for SessionState {
    fn default() -> Self {
        Self {
            session_cost: 0.0,
            session_cost_cny: 0.0,
            pending_turn_cost: 0.0,
            pending_turn_cost_cny: 0.0,
            pending_turn_total_tokens: 0,
            pending_turn_input_tokens: 0,
            pending_turn_output_tokens: 0,
            pending_turn_cache_hit_tokens: 0,
            pending_turn_cache_miss_tokens: 0,
            pending_turn_cache_write_tokens: 0,
            subagent_cost: 0.0,
            subagent_cost_cny: 0.0,
            subagent_usage_sources: codewhale_engine::cost_status::OrderedFingerprintSet::new(),
            pinned_late_usage_sources: HashSet::new(),
            accounted_usage_sources: Default::default(),
            displayed_cost_high_water: 0.0,
            displayed_cost_high_water_cny: 0.0,
            last_prompt_tokens: None,
            last_completion_tokens: None,
            last_prompt_cache_hit_tokens: None,
            last_prompt_cache_miss_tokens: None,
            last_reasoning_replay_tokens: None,
            total_tokens: 0,
            total_conversation_tokens: 0,
            total_input_tokens: 0,
            total_cache_hit_tokens: 0,
            total_cache_miss_tokens: 0,
            total_cache_write_tokens: 0,
            total_output_tokens: 0,
            subagent_cache_hit_tokens: None,
            subagent_cache_miss_tokens: None,
            subagent_cache_write_tokens: None,
            cost_priced_turns: 0,
            cost_unpriced_turns: 0,
            cost_cny_priced_turns: 0,
            cost_cny_unpriced_turns: 0,
            cost_unpriced_reasons: BTreeSet::new(),
            cost_cny_unpriced_reasons: BTreeSet::new(),
            cost_unpriced_classes: BTreeSet::new(),
            cost_pricing_provenances: BTreeSet::new(),
            cost_live_pricing_defects: BTreeSet::new(),
            cost_live_pricing_unusable_defects: BTreeSet::new(),
            cost_route_receipts: BTreeSet::new(),
            cost_coverage_unknown_legacy: false,
            turn_cache_history: VecDeque::new(),
            last_cache_inspection: None,
            last_warmup_key: None,
            last_tool_catalog: None,
            last_tool_request_snapshot: None,
            last_base_url: None,
        }
    }
}

impl SessionState {
    /// Reset the accumulated token breakdown fields to zero.
    pub fn reset_token_breakdown(&mut self) {
        self.total_input_tokens = 0;
        self.total_cache_hit_tokens = 0;
        self.total_cache_miss_tokens = 0;
        self.total_cache_write_tokens = 0;
        self.total_output_tokens = 0;
        self.subagent_cache_hit_tokens = None;
        self.subagent_cache_miss_tokens = None;
        self.subagent_cache_write_tokens = None;
        self.clear_pending_turn_usage();
    }

    /// Add one provider-reported model-call receipt to the display-only
    /// in-flight ledger. The cache split mirrors the authoritative
    /// `TurnComplete` accounting path.
    pub fn accrue_pending_turn_usage(&mut self, usage: &Usage) {
        self.pending_turn_total_tokens = self
            .pending_turn_total_tokens
            .saturating_add(usage.input_tokens.saturating_add(usage.output_tokens));
        self.pending_turn_input_tokens = self
            .pending_turn_input_tokens
            .saturating_add(usage.input_tokens);
        self.pending_turn_output_tokens = self
            .pending_turn_output_tokens
            .saturating_add(usage.output_tokens);
        if usage.prompt_cache_hit_tokens.is_some()
            || usage.prompt_cache_miss_tokens.is_some()
            || usage.prompt_cache_write_tokens.is_some()
        {
            let classes = codewhale_engine::pricing::token_usage_for_pricing(usage);
            self.pending_turn_cache_hit_tokens = self
                .pending_turn_cache_hit_tokens
                .saturating_add(u32::try_from(classes.cache_read).unwrap_or(u32::MAX));
            self.pending_turn_cache_miss_tokens = self
                .pending_turn_cache_miss_tokens
                .saturating_add(u32::try_from(classes.input).unwrap_or(u32::MAX));
            self.pending_turn_cache_write_tokens = self
                .pending_turn_cache_write_tokens
                .saturating_add(u32::try_from(classes.cache_write).unwrap_or(u32::MAX));
        }
    }

    /// Clear the active turn's display-only token deltas before the
    /// authoritative cumulative usage is reconciled.
    pub fn clear_pending_turn_usage(&mut self) {
        self.pending_turn_total_tokens = 0;
        self.pending_turn_input_tokens = 0;
        self.pending_turn_output_tokens = 0;
        self.pending_turn_cache_hit_tokens = 0;
        self.pending_turn_cache_miss_tokens = 0;
        self.pending_turn_cache_write_tokens = 0;
    }

    pub fn displayed_total_tokens(&self) -> u32 {
        self.total_tokens
            .saturating_add(self.pending_turn_total_tokens)
    }

    pub fn displayed_total_conversation_tokens(&self) -> u32 {
        self.total_conversation_tokens
            .saturating_add(self.pending_turn_total_tokens)
    }

    pub fn displayed_total_input_tokens(&self) -> u32 {
        self.total_input_tokens
            .saturating_add(self.pending_turn_input_tokens)
    }

    pub fn displayed_total_output_tokens(&self) -> u32 {
        self.total_output_tokens
            .saturating_add(self.pending_turn_output_tokens)
    }

    pub fn displayed_total_cache_hit_tokens(&self) -> u32 {
        self.total_cache_hit_tokens
            .saturating_add(self.pending_turn_cache_hit_tokens)
    }

    pub fn displayed_total_cache_miss_tokens(&self) -> u32 {
        self.total_cache_miss_tokens
            .saturating_add(self.pending_turn_cache_miss_tokens)
    }

    pub fn displayed_total_cache_write_tokens(&self) -> u32 {
        self.total_cache_write_tokens
            .saturating_add(self.pending_turn_cache_write_tokens)
    }
}

/// Evidence collected during a turn for the post-turn receipt.
#[derive(Debug, Clone)]
pub struct ToolEvidence {
    pub tool_name: String,
    pub summary: String,
}

pub(crate) struct LocalOllamaProbe {
    pub task:
        tokio::task::JoinHandle<Option<codewhale_engine::local_ollama::LiveLocalOllamaCatalog>>,
    pub requested: bool,
}

#[derive(Debug, Clone)]
pub(crate) struct PendingProviderSwitch {
    pub previous_provider: ProviderKind,
    pub previous_model: String,
    pub previous_model_ids_passthrough: bool,
    pub previous_route_limits: Option<RouteLimits>,
    pub previous_route_base_url: String,
    pub previous_context_window_source: codewhale_engine::route_runtime::ContextWindowSource,
    pub previous_context_window: Option<codewhale_engine::route_runtime::ContextWindowResolution>,
    pub previous_context_window_override: Option<u32>,
    pub previous_config: Config,
    pub previous_onboarding: OnboardingState,
    pub previous_onboarding_needs_api_key: bool,
    pub previous_api_key_env_only: bool,
}

/// Opaque completion returned by a spawned dispatch task. It carries the
/// captured data needed to apply success or rollback on the event loop.
pub type DispatchApplyFn = Box<
    dyn FnOnce(
            &mut App,
            &codewhale_engine::core::engine::EngineHandle,
            &codewhale_runtime::config::Config,
        ) -> anyhow::Result<()>
        + Send,
>;

/// Global UI state for the TUI.
#[allow(clippy::struct_excessive_bools)]
/// A route change made in-session that the user has not yet decided how to
/// save. Route changes are temporary by default; persisting them requires an
/// explicit command (`/fleet save`, `/fleet save-as` or `/model save-default`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PendingRouteSave {
    /// Provider identity the session is now on.
    pub provider_identity: String,
    /// Exact model id the session is now on.
    pub model: String,
    /// The selected Fleet at change time, when one exists.
    pub fleet: Option<(String, codewhale_engine::fleet::store::FleetScope)>,
}

/// Write `provider_identity`/`model` to the user-global config as the route the next
/// launch should open with, and return the line to show the operator.
fn persist_route_as_startup_default(
    locale: Locale,
    identity: &codewhale_runtime::config::ProviderIdentity,
    model: &str,
) -> String {
    let route = format!("{}/{model}", identity.key);
    match try_persist_route_as_startup_default(identity, model) {
        Ok(()) => tr(locale, MessageId::RouteSaveRememberedDefault).replace("{route}", &route),
        Err(err) => tr(locale, MessageId::RouteSaveFailed).replace("{error}", &err.to_string()),
    }
}

fn try_persist_route_as_startup_default(
    identity: &codewhale_runtime::config::ProviderIdentity,
    model: &str,
) -> anyhow::Result<()> {
    let path = codewhale_runtime::config::home_config_path()
        .ok_or_else(|| anyhow::anyhow!("Cannot resolve the user-global model configuration."))?;
    codewhale_engine::route_preferences::persist_provider_selection(
        Some(&path),
        identity,
        Some(model),
    )
    .map(|_| ())
}

/// Caller scope captured by a background catalog scan; results never install
/// into a different workspace, plugin snapshot or extension lifetime.
#[derive(Clone)]
pub(crate) struct SkillCacheScope {
    pub(crate) epoch: u64,
    pub(crate) workspace: std::path::PathBuf,
    pub(crate) skills_dir: std::path::PathBuf,
    pub(crate) config: std::sync::Arc<codewhale_runtime::config::SkillsConfig>,
    pub(crate) plugins: std::sync::Arc<codewhale_plugins::PluginRegistry>,
}

pub(crate) const MAX_QUEUED_MESSAGES: usize = 64;

pub struct App {
    pub mode: AppMode,
    /// Registered hotbar actions available for future slot config/render layers.
    pub hotbar_actions: HotbarActionRegistry,
    /// Composer sub-state (input, cursor, history, menus).
    pub composer: ComposerState,
    /// Viewport sub-state (scroll, cache, selection).
    pub viewport: ViewportState,
    /// Ocean work-surface state. Kept separate from transcript/sidebar state
    /// so the replacement shell can be removed or promoted as one unit.
    pub work_surface: crate::tui::work_surface::WorkSurfaceState,
    pub pet_watch: crate::tui::pet_watch::PetWatch,
    /// Cell-rendered previews of the images attached to this draft. Decoded
    /// off-thread; painting only ever reads a ready thumbnail. Boxed so the
    /// cache's channels and maps do not grow every `App` on the stack.
    pub attachment_preview: Box<crate::tui::image_preview::ThumbnailCache>,
    /// Goal sub-state.
    pub goal: HostGoalState,
    /// Session sub-state (cost, tokens, telemetry).
    pub session: SessionState,
    /// Active tool restriction from custom slash command frontmatter.
    /// `None` means the current turn may use the normal tool set.
    pub active_allowed_tools: Option<Vec<String>>,
    /// True when the active custom slash command opted into pause/resume.
    pub pausable: bool,
    /// A route change made in-session awaits an explicit save decision. When
    /// set, the next key press opens the route-save prompt unless a modal is
    /// already open.
    pub pending_route_save: Option<PendingRouteSave>,
    /// True after Esc paused a pausable command and before it is resumed or cancelled.
    pub paused: bool,
    /// Saved custom-command objective while the command is paused.
    pub paused_goal_objective: Option<String>,
    pub history: Vec<HistoryCell>,
    pub history_version: u64,
    /// Bumped when destructive reindexing could make a cached Space owner name
    /// a different cell before redraw; ordinary streaming revisions preserve it.
    pub(crate) transcript_identity_epoch: u64,
    /// Per-cell revision counter, kept in lockstep with `history`.
    pub history_revisions: Vec<u64>,
    /// Cached tool-run grouping for transcript collapse. The detector is
    /// keyed by the same mutation generation that invalidates transcript
    /// cells, so idle frames do not rescan the full history.
    pub(crate) tool_run_cache: ToolRunCache,
    /// Monotonic counter used to issue fresh per-cell revisions.
    pub next_history_revision: u64,
    /// Engine transcript mirror, shared rather than copied per event
    /// (#6214 T2). Reads dereference to the `Vec`; mutations go through
    /// [`App::api_messages_mut`] and copy-on-write only while an engine
    /// snapshot is outstanding.
    pub api_messages: Arc<Vec<Message>>,
    /// When each `api_messages` entry landed, index-aligned. The persisted
    /// journal's `created_at` reads from these stamps, so a save rewrites
    /// neither an entry's content nor its time — appends during a turn stay
    /// spread across the session's real timeline instead of collapsing to
    /// the save instant. Maintained by the `*_api_messages` helpers; a
    /// length-mismatched site degrades to save-time stamps, never to a
    /// dropped message.
    pub api_message_stamps: Vec<DateTime<Utc>>,
    /// Why the live window's first message last changed, kept until the next
    /// snapshot reports it in `session.window.rerooted`.
    pub(crate) window_reroot_cause: Option<&'static str>,
    /// Full saved history, including inactive branches. API messages remain
    /// the active projection; snapshots reconcile it without rebuilding IDs.
    pub session_journal: codewhale_runtime::session_tree::SessionJournal,
    /// User-visible assistant text that crossed typed completion boundaries.
    /// Receipts are aligned to transcript cells because provider context can
    /// be compacted or purged without changing what remains visible.
    completed_assistant_outputs: Vec<CompletedAssistantOutputReceipt>,
    /// Exact completed Plan text awaiting this session/turn's host answer.
    pub(crate) pending_plan_handoff: Option<crate::tui::plan_handoff::PendingPlanHandoff>,
    pub(crate) context_token_cache: RefCell<ContextTokenCache>,
    /// Typed account-owned browser relay for this exact TUI session.
    pub remote_control: codewhale_app_server::remote_control::RemoteControlController,
    pub start_remote_control_on_launch: bool,
    pub is_loading: bool,
    /// One local report edit awaiting the ordinary composer dispatch.
    pub(crate) feedback_dispatch: Option<crate::tui::ui::feedback_host::EditReady>,
    /// Sender for spawned dispatch tasks to report completion back to the
    /// event loop. The closure is called with `&mut App` so the async phase
    /// never needs `&mut App` while awaiting network I/O (#4605).
    pub dispatch_completion_tx: Option<tokio::sync::mpsc::Sender<DispatchApplyFn>>,
    /// True while a spawned dispatch task is in flight (#4605). Set in the
    /// sync prepare phase and cleared when the completion closure runs, so a
    /// submit after an Esc-cancel (which clears `is_loading`) still queues
    /// instead of spawning a second dispatch that could reorder ops.
    pub dispatch_in_flight: bool,
    /// Cancels the in-flight dispatch task (#6800). Tripped by a local turn
    /// cancel or stall recovery so the dispatch fails back to the composer
    /// instead of holding `dispatch_in_flight` for its whole bound.
    pub dispatch_cancel: Option<tokio_util::sync::CancellationToken>,
    pub(crate) preparing_steers: VecDeque<crate::tui::ui::PreparingSteer>,
    pub(crate) steer_cancel: tokio_util::sync::CancellationToken,
    pub(crate) preview_cancel: tokio_util::sync::CancellationToken,
    /// A clipboard read still running off the UI thread.
    pub(crate) pending_paste: Option<crate::tui::paste::PendingPaste>,
    pub paste_shortcut_press_seen: bool,
    /// Whether the once-per-turn provider-wait incident (#3095) has already
    /// been logged for the current turn.
    pub provider_wait_incident_logged: bool,
    /// Ghost-text follow-up suggestion shown in the composer when empty.
    /// Generated asynchronously after each completed turn; cleared on new input.
    pub prompt_suggestion: Option<String>,
    /// Read-only view of the current Config, refreshed by its notification delta owner.
    pub notification_settings: codewhale_config::notifications::NotificationsConfig,
    /// Monotonic turn counter for stale-suggestion protection. Incremented on
    /// each TurnStarted; background suggestion tasks capture the token and
    /// discard their result if the token no longer matches.
    pub prompt_suggestion_gen: std::sync::atomic::AtomicU64,
    /// Queue new submissions while browsing offline or recovering provider setup.
    pub offline_mode: bool,
    /// Whether an `EngineEvent::Error` has already been posted for the
    /// current turn. Suppresses the redundant "Turn failed:" status line
    /// that `TurnComplete { error: .. }` would otherwise emit on top of
    /// the in-transcript error cell.
    pub turn_error_posted: bool,
    /// Text of the error cell posted for the current turn, when
    /// `turn_error_posted`. A turn that then ends `Failed` persists exactly
    /// this text, so resume shows what the live transcript showed.
    pub(crate) turn_error_notice: Option<String>,
    pub(crate) turn_error_cause: Option<codewhale_engine::llm_error_envelope::ProviderFailureCause>,
    /// Recent status toasts (ephemeral, newest at back).
    pub status_toasts: VecDeque<StatusToast>,
    /// Metrics-line label (e.g. `↑ v0.9.5`) set once by the fire-and-forget
    /// startup version check when a newer stable release exists. Drives the
    /// persistent update notice so the affordance survives
    /// the transient toast without nagging (FINISH-0.9.4 #14).
    pub update_available: Option<String>,
    /// Sticky status toast used for important warnings/errors.
    pub sticky_status: Option<StatusToast>,
    /// Prevents the same pressure condition from immediately re-arming after
    /// the operator explicitly dismisses its sticky warning. Reset when the
    /// pressure falls below the warning threshold or compaction starts.
    pub context_pressure_warning_dismissed:
        Option<codewhale_runtime::context_budget::PressureLevel>,
    /// Last on-disk plugin catalog stamp we already nudged `/plugin reload` for.
    pub plugin_reload_nudge_stamp: Option<codewhale_plugins::PluginCatalogStamp>,
    /// Last idle catalog fingerprint poll, so disk changes can surface between turns.
    pub last_plugin_catalog_poll: Option<Instant>,
    pub mcp_config_watch: Option<crate::tui::plugin_suggestions::McpConfigWatch>,
    /// Live composer plugin CTA (debounce + one match, never auto-install).
    pub plugin_cta: crate::tui::plugin_suggestions::PluginCtaState,
    pub model: String,
    /// Persisted model selections by provider name. Loaded from settings so
    /// `/model` and the picker can surface saved provider-specific choices.
    pub provider_models: HashMap<String, String>,
    literal_auto_providers: std::collections::HashSet<String>,
    /// Which routes this person actually used recently (#6533): built from
    /// saved sessions off the UI thread at startup, bumped on route switches.
    /// The `/model` picker's default view ranks by it.
    pub route_usage: codewhale_engine::model_relevance::SharedRouteUsage,
    /// Non-secret declarations from the loaded config snapshot. Completion
    /// reads this snapshot without reloading credentials on each keystroke.
    pub configured_models: Vec<codewhale_config::catalog::configured::ConfiguredModel>,
    /// Exact provider/model pins loaded from settings, in user order.
    pub pinned_models: Vec<codewhale_runtime::settings::PinnedModel>,
    /// When true, the model is auto-selected rather than using a fixed
    /// model. The `/model auto` command sets this. The flash classifier
    /// picks the per-turn model when available; otherwise the configured
    /// default model is used (no request-content signal).
    pub auto_model: bool,
    /// Last concrete model chosen while `auto_model` is active.
    pub last_effective_model: Option<String>,
    pub(crate) last_effective_budget: Option<AutoRouteBudget>,
    /// Provider that actually served the latest auto-routed turn.
    pub last_effective_provider: Option<ProviderKind>,
    /// Exact non-secret identity for the provider that served the latest Auto
    /// turn. This matters for named custom providers, which all share the
    /// `ProviderKind::Custom` enum variant.
    pub(crate) last_effective_provider_identity: Option<String>,
    /// Auto decision metadata for the most recently resolved Auto turn.
    pub(crate) last_auto_route_receipt: Option<codewhale_engine::model_routing::AutoRouteReceipt>,
    /// Route selected for the next turn, retained for in-flight UI details
    /// until the engine confirms the authoritative `TurnStarted` route.
    pub pending_turn_route: Option<(ProviderKind, String, bool)>,
    /// Auto decision metadata waiting to be paired with `pending_turn_route`.
    pub(crate) pending_auto_route_receipt:
        Option<codewhale_engine::model_routing::AutoRouteReceipt>,
    /// Authoritative lifecycle metadata attached to the most recent
    /// `TurnStarted`. Kept separate from `pending_turn_route` so a preceding
    /// compaction completion cannot consume the next model turn's route.
    pub active_turn: Option<ActiveTurnMetadata>,
    /// Current API provider (mirrors `Config::api_provider`).
    /// Updated by `/provider` switches so the UI/commands can read the
    /// active backend without re-deriving it from the live config.
    pub api_provider: ProviderKind,
    /// The resolved startup config named a provider or model. Capture this
    /// before runtime synchronization writes even the built-in route to Config;
    /// missing credentials must not make that choice eligible for discovery.
    pub(crate) startup_route_configured: bool,
    /// Exact configured provider key for persistence and route restoration.
    /// Built-ins use their canonical slug; named custom providers retain the
    /// user-owned key instead of collapsing to `custom`.
    pub(crate) provider_identity: Option<codewhale_runtime::config::ProviderIdentity>,
    /// Primary provider plus configured fallback providers for this session.
    pub provider_chain: Option<ProviderChain>,
    /// Per-provider auth/local readiness snapshot for the fallback chain (#2574).
    ///
    /// Captured at startup alongside `provider_chain` (where the live `Config` is
    /// in scope). `advance_fallback` consults it to skip chain entries that
    /// cannot serve a turn — hosted providers missing a key — while local
    /// providers (Ollama/vLLM/SGLang) are always ready. Stored as `(provider,
    /// ready)` pairs; lookups fall back to "ready" for providers not present so
    /// an unknown entry is tried rather than silently skipped.
    provider_readiness: Vec<(codewhale_runtime::config::ProviderIdentity, bool)>,
    /// Session-local evidence from real provider requests and verification
    /// probes. Unlike `provider_readiness` above, this never treats a saved key
    /// as proof that the endpoint is healthy.
    pub(crate) provider_health: codewhale_engine::provider_readiness::ProviderReadinessSnapshot,
    /// Human-readable description of the last provider fallback event.
    pub last_fallback_reason: Option<String>,
    /// True when the active provider/base URL accepts arbitrary model IDs
    /// verbatim rather than DeepSeek-only aliases.
    pub model_ids_passthrough: bool,
    /// Resolved provider/model route limits for the active runtime route.
    pub active_route_limits: Option<RouteLimits>,
    /// Exact resolved endpoint for the active runtime route. This stays
    /// separate from persisted config so endpoint-sensitive compatibility
    /// (notably Kimi Code's bare `k3`) is never inferred from a provider name
    /// alone.
    pub active_route_base_url: String,
    /// Provenance for `active_route_limits`' effective context window. This
    /// is an operator-facing receipt, not a claim about provider billing.
    pub active_context_window_source: codewhale_engine::route_runtime::ContextWindowSource,
    pub(crate) active_context_window:
        Option<codewhale_engine::route_runtime::ContextWindowResolution>,
    /// User-configured provider context-window override for the active route.
    pub active_context_window_override: Option<u32>,
    /// `[providers.<id>.model_context_windows]` for the active provider
    /// identity, keyed by exact wire model id (#6108). A hit wins over
    /// `active_context_window_override` for that model only.
    pub active_model_context_windows: Option<std::collections::BTreeMap<String, u32>>,
    /// Pending provider transition for transactional rollback when the next
    /// auth failure indicates the new provider cannot be used.
    pub pending_provider_switch: Option<PendingProviderSwitch>,
    /// Current live reasoning-effort selection. Route changes may normalize
    /// this value; the raw user choice remains in
    /// [`Self::reasoning_effort_preference`].
    pub reasoning_effort: ReasoningEffort,
    /// Raw explicit user preference, before any fixed provider/model route
    /// normalizes it. `None` means the current live tier is an implicit route
    /// default or compatibility inference and must not constrain Auto routing.
    pub(crate) reasoning_effort_preference: Option<ReasoningEffort>,
    pub(crate) configured_reasoning_source:
        Option<codewhale_runtime::config::PreferenceConfigSource>,
    pub(crate) fleet_reasoning_applied: bool,
    /// Last effective thinking receipt for the most recently accepted route.
    pub(crate) last_effective_reasoning_effort: Option<EffectiveReasoningEffort>,
    pub workspace: PathBuf,
    /// Effective `[workflow]` table for this session (`/workflow settings`).
    pub workflow_config: codewhale_config::WorkflowConfigToml,
    /// Effective `[goal] max_continuations` backstop; `0` means unlimited.
    pub goal_max_continuations: u32,
    /// Effective `[goal] enforce_token_budget`; `true` makes a goal's token
    /// budget a hard stop instead of advisory telemetry (#6013).
    pub goal_enforce_token_budget: bool,
    /// Typed engine lifecycle state for the cancellable between-turn wait.
    pub goal_continuation_waiting: bool,
    /// Effective explicit/managed filesystem scope captured at startup. The
    /// named permission posture supplies the default when this is `None`.
    pub configured_sandbox_mode: Option<String>,
    /// Configured `sandbox_network_access`. `None`/`Some(false)` keep the
    /// workspace-write sandbox network-restricted.
    pub configured_sandbox_network: Option<bool>,
    /// The sandbox backend this platform+config can actually enforce with,
    /// resolved once at startup. `None` means there is NO enforcement
    /// available (Linux with `prefer_bwrap = false` or no working bwrap, and
    /// all Windows), so surfaces must not claim the session is sandboxed
    /// (2026-08-04 audit).
    pub sandbox_backend: Option<codewhale_sandbox::SandboxType>,
    /// Off-event-loop worker for durable Lane control writes. `/lane interrupt`
    /// submits here instead of tearing down a Runtime on the composer thread
    /// (#4022).
    pub lane_control: codewhale_runtime::lane_control::LaneControlQueue,
    /// Immutable plugin catalogue scoped to this App's effective workspace.
    pub plugin_registry: std::sync::Arc<codewhale_plugins::PluginRegistry>,
    pub config_path: Option<PathBuf>,
    pub config_profile: Option<String>,
    /// Legacy executable plugin-tool directory resolved from the already
    /// loaded configuration. Slash-command inventory must not reload the full
    /// config (and thereby re-read credential-bearing fields) merely to find
    /// this path.
    pub legacy_plugin_tools_dir: Option<PathBuf>,
    pub mcp_config_path: PathBuf,
    pub skills_dir: PathBuf,
    pub skills_config: std::sync::Arc<codewhale_runtime::config::SkillsConfig>,
    /// Whether the optional project context pack was enabled when this
    /// session loaded its configuration. Context diagnostics consult this
    /// source of truth even before the first system prompt is assembled.
    pub project_context_pack_enabled: bool,
    /// Path to the user-memory file (#489). Always populated; only
    /// consulted when `use_memory` is `true`.
    pub memory_path: PathBuf,
    /// Whether the user-memory feature is enabled (#489). Mirrors
    /// `Config::memory_enabled()` at app boot. Used by the `# foo`
    /// composer interception,
    /// the `/memory` slash command, and tool registration for
    /// `remember`.
    pub use_memory: bool,
    pub use_mouse_capture: bool,
    /// When true, plain Up/Down on an empty composer scroll the transcript
    /// instead of navigating input history.  Defaults to `true` when mouse
    /// capture is off: terminals that convert mouse-wheel events to arrow-key
    /// sequences (e.g. Windows CMD without `WT_SESSION`) get page-scrolling
    /// without any explicit config (#1443).
    pub composer_arrows_scroll: bool,
    /// Data-side cap for the `@`-mention popup. The renderer still limits the
    /// visible rows to available terminal height.
    pub mention_menu_limit: usize,
    /// Maximum workspace depth for `@`-mention completion walks. `0` means
    /// unlimited depth.
    pub mention_walk_depth: usize,
    /// `@`-mention completion behavior: fuzzy workspace search or deterministic
    /// directory browser.
    pub mention_menu_behavior: String,
    /// Follow symbolic links during workspace file discovery walks.
    /// When `true`, symlinked directories are traversed, enabling
    /// multi-project workspaces.
    pub workspace_follow_symlinks: bool,
    pub use_bracketed_paste: bool,
    pub use_paste_burst_detection: bool,
    /// Set to `true` the first time a real `Event::Paste` arrives during a
    /// session. Once set, `handle_paste_burst_key` short-circuits — there's
    /// no point running the rapid-keypress heuristic on a terminal that
    /// already delivers paste-as-event correctly. Avoids paste-burst false
    /// positives on Ghostty / iTerm2 / WezTerm / Windows Terminal where
    /// fast typing or IME commits could otherwise be mis-classified as a
    /// paste burst (#1322 follow-up).
    pub bracketed_paste_seen: bool,
    /// A non-Windows terminal on the verified `Event::Paste` allowlist may
    /// skip the rapid-keystroke heuristic from the first keystroke. Windows
    /// input requires `bracketed_paste_seen`: a terminal name or WT_SESSION
    /// does not prove that the input backend delivers paste events (#6427).
    /// Resolved once at startup, so tests and headless runs stay hermetic.
    pub bracketed_paste_trusted: bool,
    pub system_prompt: Option<SystemPrompt>,
    pub instruction_assembly:
        Option<std::sync::Arc<codewhale_engine::project_context::InstructionAssembly>>,
    pub auto_compact: bool,
    pub auto_compact_user_configured: bool,
    pub auto_compact_threshold_percent: f64,
    /// `[compaction] summary_instructions` resolved at startup (#5956): the
    /// standing operator suffix appended to every summarizer prompt, manual
    /// and automatic.
    pub compaction_summary_instructions: Option<String>,
    /// `[compaction] retained_user_message_tokens` resolved and clamped at
    /// startup (#5956).
    pub compaction_retained_user_message_tokens: usize,
    pub stopped_turn: bool,
    pub calm_mode: bool,
    pub low_motion: bool,
    pub constrained_frame_rate: bool,
    /// The ambient animation clock, in clamped milliseconds. Creature and
    /// water positions are pure functions of this value; advancing it by at
    /// most [`App::AMBIENT_MAX_STEP_MS`] per sampled frame keeps motion
    /// continuous when draws arrive in bursts (fast token streams previously
    /// sampled raw wall-clock time at irregular gaps, so fish "teleported"
    /// between frames — captains-log #16).
    pub ambient_clock_ms: u128,
    /// When the ambient clock last advanced; `None` until the first sample.
    pub ambient_clock_sampled_at: Option<Instant>,
    /// When the shell last became fully idle (no turn, no live sub-agents,
    /// no active durable tasks, completion exhale finished). After a short
    /// grace of gentle motion the aquarium settles to a genuinely still
    /// scene instead of repainting an idle screen forever.
    pub ambient_idle_since: Option<Instant>,
    pub ambient_life_held_ms: Option<u128>,
    /// Start of the underwater shell's one-shot successful-turn exhale.
    /// Kept separate from the ambient ocean clock so completion can settle
    /// once without restarting or repainting the transcript field.
    pub ocean_completion_started_at: Option<Instant>,
    /// History length at the current turn boundary. Successful completion
    /// uses this stable index to settle only the receipts produced by that
    /// turn, never old transcript rows.
    pub ocean_turn_history_start: usize,
    /// First committed history cell participating in the current one-shot
    /// receipt-settle cascade.
    pub ocean_receipt_settle_start: Option<usize>,
    /// Enables the authored underwater phase and ambient motion system.
    pub fancy_animations: bool,
    /// Typed appearance treatment; appearance is independent from motion
    /// settings, and every underwater treatment keeps ambient life.
    /// Focus-context texture prototype mode (#4823), parsed once from the
    /// `focus_texture` setting. `Off` by default; while off the modal render
    /// path is byte-identical to the pre-prototype path.
    pub focus_texture: crate::tui::focus_texture::FocusTextureMode,
    /// Distinct pre-session menu. Once dismissed, the normal idle ocean owns
    /// the empty session and this state stays hidden.
    pub launch: LaunchState,
    /// Mouse-selected launch action, consumed by the async UI loop.
    pub pending_launch_action: Option<crate::tui::underwater::LaunchAction>,
    /// Mouse click on the live composer's `[↵]` send target. The async UI loop
    /// consumes it through the same submit dispatcher as Enter.
    pub pending_composer_submit: Option<ComposerSubmitChord>,
    /// Mouse-selected hotbar slot, consumed by the async UI loop.
    pub pending_hotbar_slot: Option<u8>,
    /// Whether the renderer should wrap each frame in DEC mode 2026
    /// synchronized output. Resolved from `Settings::synchronized_output`
    /// at construction; `auto`/`on` → `true`, `off` → `false`. The Ptyxis
    /// auto-detect path in `Settings::apply_env_overrides` flips `auto`
    /// to `off` before App is built, so by the time we read this flag in
    /// the draw loop the decision is already made. See the
    /// `Settings::synchronized_output` doc for the user-facing knob.
    pub synchronized_output_enabled: bool,
    /// Header status-indicator chip mode. `"cw"` is the static default;
    /// `"whale"` and `"dots"` preserve the animated legacy choices, while
    /// `"off"` hides the chip. Loaded from settings and changed via
    /// `/config status_indicator <cw|whale|dots|off>`.
    pub status_indicator: String,
    pub show_thinking: bool,
    pub thinking_highlight: bool,
    pub thinking_default_expanded: bool,
    pub thinking_preview_lines: usize,
    pub help_expand_groups: bool,
    pub pin_last_prompt: bool,
    pub verbose_transcript: bool,
    pub show_tool_details: bool,
    /// Inline presentation mode for successful structured File mutations.
    /// Exact evidence remains attached to each mutation receipt in all modes.
    pub inline_diff_mode: InlineDiffMode,
    pub ui_locale: Locale,
    pub constitution_reviewed_digest: Option<String>,
    pub cost_currency: CostCurrency,
    /// Route payment truth. Model pricing alone cannot distinguish metered
    /// API calls from OAuth or token-plan quota.
    pub billing_presentation: codewhale_engine::route_billing::BillingPresentation,
    pub chrome_density: codewhale_runtime::settings::ChromeDensity,
    pub composer_density: ComposerDensity,
    pub composer_border: bool,
    pub composer_multiline_mode: bool,
    /// Voice input state — toggled by `/voice` and the voice hotbar action.
    pub voice_enabled: bool,
    /// Auto-send after transcription when the transcript ends with an
    /// explicit send instruction ("send it" / "发送"). Toggled by `/voice-send`.
    pub voice_send_enabled: bool,
    /// AI-assisted dictation that sees the current composer text.
    /// Toggled by `/voice-control`.
    pub voice_control_enabled: bool,
    pub transcript_spacing: TranscriptSpacing,
    /// Prose wrap cap from `[transcript] prose_measure` (#5436). `None`
    /// means prose uses the full content width, like tool/status cells.
    pub(crate) prose_measure: Option<u16>,
    /// Sidebar hover state for mouse tooltip support.
    pub sidebar_hover: SidebarHoverState,
    /// Current hover tooltip text, if any.
    pub sidebar_hover_tooltip: Option<String>,
    /// Last successfully rendered Work panel summary. Transient mutex misses
    /// Browsing context from the last dismissed `/model` picker, so reopening
    /// restores the view mode and highlighted row instead of resetting to the
    /// top (#4109 picker memory). Session-scoped, never persisted.
    pub model_picker_memory: Option<ModelPickerMemory>,
    pub(crate) onboarding_model_choice: Option<codewhale_runtime::config::ProviderIdentity>,
    pub external_agents: Vec<codewhale_app_server::runtime_api::ExternalAgentDiscoveryRow>,
    pub external_agents_rx: Option<
        tokio::sync::oneshot::Receiver<
            Vec<codewhale_app_server::runtime_api::ExternalAgentDiscoveryRow>,
        >,
    >,
    pub external_agent: Option<crate::tui::external_agent::ExternalAgentSession>,
    /// Browsing context from the last dismissed `/provider` picker.
    pub provider_picker_memory: Option<ProviderPickerMemory>,
    /// Last known mouse position for tooltip placement.
    pub last_mouse_pos: Option<(u16, u16)>,
    /// Whether the session-context panel is enabled (#504).
    pub context_panel: bool,
    /// Whether the persistent Sessions rail is enabled (#2934). Opt-in.
    pub sessions_rail: bool,
    /// Minimum number of consecutive safe tool cells needed for auto-collapse.
    ///
    /// Fixed at 3 for v0.9.x (#3256 decision): not a user setting. Rollups need
    /// enough cells to be readable; exposing a knob without UX for partial
    /// runs would just recreate the pre-collapse noise floor.
    pub tool_collapse_threshold: usize,
    /// Tool runs the user explicitly expanded. Stores original history indices.
    pub expanded_tool_runs: HashSet<usize>,
    pub turn_work_durations: HashMap<usize, Duration>,
    pub turn_durations_revision: u64,
    pub active_turn_user_index: Option<usize>,
    /// Current dense tool-run collapse behavior.
    pub tool_collapse_mode: ToolCollapseMode,
    /// File-tree pane state. `None` when hidden; `Some` when visible.
    pub file_tree: Option<crate::tui::file_tree::FileTreeState>,
    /// Whether the file-tree pane was actually rendered in the last frame.
    /// Set false when the terminal is too narrow to show the tree.
    pub file_tree_visible: bool,
    pub compact_threshold: usize,
    pub max_input_history: usize,
    pub allow_shell: bool,
    pub verbosity: Option<String>,
    pub max_subagents: usize,
    /// Per-SSE-chunk idle timeout for streamed turns, in seconds.
    pub stream_chunk_timeout_secs: u64,
    /// Cached sub-agent snapshots for UI views.
    pub subagent_cache: Vec<SubAgentResult>,
    /// First time this TUI observed each terminal sub-agent card.
    pub subagent_terminal_seen_at: HashMap<String, Instant>,
    /// Last known per-agent progress text for running sub-agents.
    pub agent_progress: HashMap<String, String>,
    /// Parent/depth metadata for live progress-only sub-agent rows.
    pub agent_progress_meta: HashMap<String, AgentProgressMeta>,
    pub delegated_writes:
        std::collections::BTreeMap<(String, u64), std::collections::BTreeSet<String>>,
    /// In-transcript sub-agent card index by `agent_id` (issue #128).
    /// Maps each live sub-agent to the `HistoryCell::SubAgent` it renders
    /// into, so successive mailbox envelopes mutate the same cell rather
    /// than spawning duplicates.
    pub subagent_card_index: HashMap<String, usize>,
    /// History index of the most recent FanoutCard. Sibling sub-agents
    /// spawned by the same `rlm` invocation route into this card; reset
    /// when a fresh fanout-family tool call starts.
    pub last_fanout_card_index: Option<usize>,
    /// Most recently observed sub-agent dispatch tool name (set on
    /// `ToolCallStarted` for `agent` / `rlm` / etc., cleared
    /// after the first `Started` mailbox envelope routes through it).
    pub pending_subagent_dispatch: Option<String>,
    /// Animation anchor for status-strip active sub-agent spinner.
    pub agent_activity_started_at: Option<Instant>,
    /// Monotonic counter for stable agent labels (#3030).
    /// Incremented each time a sub-agent is spawned; used to generate
    /// "Agent 1", "Agent 2", etc.
    pub agent_counter: u64,
    /// Maps raw agent_id to a stable user-facing label (#3030).
    /// Populated when `AgentSpawned` fires; read by sidebar rendering.
    pub agent_label_map: HashMap<String, String>,
    /// Background work (agents, shells, durable tasks) that finished since
    /// the last notice, named the way every surface names it. Drained by one
    /// batched notice (#6565).
    pub background_finished: Vec<crate::tui::background_finished::FinishedWork>,
    /// Background shells by owning session, oldest first, capped per session
    /// at [`crate::tui::background_finished::MAX_FINISHED_SHELLS`]. They stay listed, muted, so
    /// a person can see what ran and how it ended (#6565).
    pub finished_shell_ids: HashMap<String, VecDeque<String>>,
    /// Completion deduplication is independent of visible rows and their cap.
    /// IDs are manager-unique; these sets live only for this TUI process.
    pub notified_shell_ids: HashSet<String>,
    pub notified_task_ids: HashSet<String>,
    /// When the latest `AgentList` snapshot arrived, so a running agent's
    /// engine idle clock keeps counting between snapshots.
    pub subagent_cache_received_at: Option<Instant>,
    /// The child whose full transcript currently owns the main conversation
    /// area and whose fork the composer addresses (`None` = main session).
    pub agent_focus: Option<crate::tui::agent_focus::AgentFocus>,
    pub(crate) agent_scroll_positions: VecDeque<(String, usize)>,
    /// Follow-ups a running child has not yet taken at its next round
    /// boundary (`agent_id` → count), from the latest `AgentList` refresh.
    pub agent_queued_follow_ups: HashMap<String, usize>,
    /// Receipts-only roster of every agent that ran this session (#5479).
    /// Updated incrementally from session-scoped agent lifecycle events and
    /// reconciled by `AgentList`; shared by `/agents`, the Agents register
    /// and the Price view.
    pub agent_roster: Vec<codewhale_engine::agent_roster::AgentRosterRow>,
    /// Original conversation owner of the retained snapshot. A process boot
    /// marker or a worker's parent run is not a conversation identity.
    pub agent_roster_session_id: Option<String>,
    /// `/agents list` asked for a one-shot transcript listing. Cleared by the
    /// `AgentList` handler that prints it.
    pub agent_roster_print_requested: bool,
    /// Last time a sub-agent progress event triggered a redraw.
    /// Used to throttle redraws under high sub-agent concurrency (#3033).
    pub last_agent_progress_redraw: Option<Instant>,
    pub ui_theme: UiTheme,
    /// Parsed `background_color` setting, kept separately from `ui_theme` so
    /// an explicit override remains distinguishable even when it happens to
    /// equal the current named theme's default surface and can still carry
    /// into previews of other themes.
    pub background_color_override: Option<Color>,
    /// Active named theme. Drives the cell-level color remap in
    /// `tui::color_compat::ColorCompatBackend` so community presets
    /// (Catppuccin, Tokyo Night, Dracula, Gruvbox) propagate to every
    /// render site, not just the handful that read `app.ui_theme`.
    pub theme_id: palette::ThemeId,
    /// Normalized persisted selector, including `custom:<name>` overlays.
    /// `theme_id` remains the resolved base theme for behavior such as the
    /// underwater surface and color-compatibility backend.
    pub theme_name: String,
    pub(crate) session_setting_overrides: std::collections::BTreeMap<String, String>,
    // Onboarding
    pub onboarding: OnboardingState,
    /// True while the startup gate for `[redaction] model_bound = "disabled"`
    /// owns the screen. The gate renders above every other surface and must
    /// be answered (confirm / keep / quit) before any session starts; see
    /// `tui::redaction_gate`.
    pub redaction_gate: bool,
    /// True while the gate shows its second, final-confirmation stage: the
    /// user already pressed 1/Y on the first stage and must confirm once more
    /// before the opt-out actually takes effect.
    pub redaction_gate_confirming: bool,
    /// Viewport position for the consent text; clamped by the gate renderer.
    pub redaction_gate_scroll: std::cell::Cell<usize>,
    pub onboarding_needs_api_key: bool,
    pub onboarding_provider: ProviderKind,
    pub onboarding_workspace_trust_gate: bool,
    /// True when onboarding opened only because a returning user's configured
    /// provider is missing its key. Esc then exits to the offline composer
    /// instead of walking back through first-run steps.
    pub onboarding_missing_key_recovery: bool,
    /// Why provider setup reopened after the provider refused the active
    /// key. The setup screen covers the transcript, so it shows this until
    /// the user leaves or completes setup.
    pub(crate) onboarding_key_rejected: Option<String>,
    /// True when the user explicitly chose "Explore offline" during onboarding
    /// (#3927). No provider was selected, no route was activated, and no secret
    /// was saved: the session browses with queued input until a route is
    /// activated later (`/provider`), which is the only thing that clears it.
    pub onboarding_explore_offline: bool,
    /// First-run route receipts: which required decisions this run contains.
    /// The surface title counts only these ("1 of 2"), never a fixed spine.
    pub onboarding_had_language_step: bool,
    pub onboarding_had_provider_step: bool,
    pub onboarding_had_trust_step: bool,
    pub local_runtime_detected: bool,
    pub(crate) local_ollama_probe: Option<LocalOllamaProbe>,
    /// True when the active credential was discovered only through an
    /// environment variable. Missing-key recovery and route rollback use this
    /// provenance to decide whether a durable provider slot still exists;
    /// credential drafts live exclusively inside `ProviderPickerView`.
    pub api_key_env_only: bool,
    // Hooks system
    pub hooks: HookExecutor,
    /// Lifecycle event outbox (`[lifecycle_outbox]` config). Disabled
    /// (all emits no-ops) when no path is configured.
    pub lifecycle_outbox: codewhale_hooks::LifecycleOutbox,
    pub yolo: bool,
    /// One-shot YOLO→Act+Bypass migration notice for this session (#0.8.68 M6).
    yolo_compat_notified: bool,
    permission_receipt_deferred: bool,
    /// One-shot notice for a settings file that still names the retired
    /// Operate mode, so the mode change is explained instead of silent.
    operate_retired_notified: bool,
    /// The single serialized owner of `settings.toml` startup-default writes
    /// (mode, thinking, model). Keeping one owner per `App` is what stops two
    /// rapid selections from interleaving their load/modify/save transactions
    /// and losing the newer one. Failures are drained by the event loop into a
    /// warning toast, so a settings write that did not land is never silently
    /// reverted on the next launch.
    pub startup_defaults: crate::tui::startup_defaults::StartupDefaultsWriter,
    /// One-shot Shift+Tab/Ctrl+T rebinding notice for this session (#0.8.68 M3).
    keybinding_migration_notified: bool,
    /// Durable Agent-era permission baseline that Plan/YOLO derive from and
    /// restore to (#3386). Refreshed from the live fields whenever the user
    /// leaves Agent mode; see [`base_policy_for_mode`] and `set_mode`.
    mode_prefs: ModeSessionPrefs,
    /// True when config/requirements supplied an approval policy. In that
    /// case the TUI-only Shift+Tab preference must not loosen it.
    approval_policy_locked: bool,
    /// True only when the controlling policy is the user's editable root
    /// config.toml key. An explicit Shift+Tab may migrate that key to the
    /// durable TUI posture; higher-precedence sources remain immutable.
    approval_policy_root_editable: bool,
    /// True only when an organization requirements file owns approval policy.
    /// Unlike a user-owned config key, this source cannot be edited in-app.
    approval_policy_requirements_managed: bool,
    pub auto_review_disabled: bool,
    pub auto_review_reviewer_model: Option<String>,
    pub exec_policy_engine: codewhale_execpolicy::ExecPolicyEngine,
    pub auto_review_broad_allow_warnings: Vec<String>,
    // Clipboard handler
    pub clipboard: ClipboardHandler,
    // Tool approval session allowlist
    pub approval_session_approved: HashSet<String>,
    /// Approval keys (or tool names) the user has denied or aborted in
    /// this session. Subsequent re-requests for the same approval key
    /// auto-deny without re-prompting (#360) — the model can retry a
    /// dangerous command after being told no, but the user shouldn't
    /// have to keep dismissing the same dialog.
    pub approval_session_denied: HashSet<String>,
    pub approval_mode: ApprovalMode,
    // Modal view stack (approval/help/etc.)
    pub view_stack: ViewStack,
    /// Last `request_user_input` prompt, retained so a failed modal submit can reopen (#1198).
    pub pending_user_input_prompt: Option<(
        String,
        codewhale_engine::tools::user_input::UserInputRequest,
    )>,
    /// Child-agent approval requests shown to the person and not yet
    /// answered, keyed by approval id (approvals C1). The footer row, the
    /// `/agents` re-open, and retiring answered cards all read this store.
    pub pending_child_requests:
        std::collections::BTreeMap<String, crate::tui::pending_requests::PendingChildRequest>,
    /// Which conversation owns each child agent this host has seen, from the
    /// agent lifecycle events. A request from another conversation's child
    /// is answered `unavailable` instead of shown here.
    pub child_agent_sessions: std::collections::HashMap<String, String>,
    /// Esc-Esc backtrack state machine (#133). `Inactive` by default; first
    /// Esc primes, second Esc opens the live-transcript overlay scoped to
    /// previous user messages so the user can rewind a turn.
    pub backtrack: crate::tui::backtrack::BacktrackState,
    pub undo_selection: bool,
    /// Current session ID for auto-save updates
    pub current_session_id: Option<String>,
    pub(crate) conversation_mode: Option<String>,
    pub(crate) conversation_mode_unavailable: Option<String>,
    /// Conversation-scoped identity installed through `Op::SetSessionRole`.
    pub(crate) session_role: Option<codewhale_engine::session_roles::SessionRole>,
    /// Role id requested by `/new --role`, installed once the fresh session has
    /// synced and before the first user turn.
    pub(crate) pending_fresh_role: Option<String>,
    pub(crate) session_write_receipt:
        Option<codewhale_engine::session_manager::SessionWriteReceipt>,
    pub(crate) session_write_owner: Option<codewhale_engine::session_manager::SessionWriteOwner>,
    /// Exclusive editor ownership, shared with outstanding queue writes.
    pub(crate) offline_queue_lease:
        Option<std::sync::Arc<codewhale_engine::session_manager::OfflineQueueLease>>,
    /// Last non-contended Work snapshot captured in this App. The outer
    /// option distinguishes "never captured" from a captured empty state.
    pub(crate) last_known_work_state: Option<Option<SessionWorkState>>,
    /// Latest bounded runtime goal projection. Persistence stores this beside
    /// the owning saved session so a resumed process rebuilds the same goal
    /// control state instead of inferring it from transcript prose.
    pub(crate) last_known_goal_state: Option<codewhale_engine::session_manager::SessionGoalState>,
    /// FIFO of accepted typed controls not yet reconciled by GoalUpdated.
    /// The durable desired state lives in `last_known_goal_state`; this queue
    /// preserves in-process ordering and mailbox retry state only.
    pub(crate) pending_goal_controls: VecDeque<PendingGoalControl>,
    pub(crate) pending_fresh_session: Option<crate::tui::ui::PendingFreshSession>,
    /// Metadata for the active session, cached in memory so automatic
    /// checkpoints never synchronously reload and parse a growing JSON file on
    /// the UI thread.
    pub(crate) current_session_metadata: Option<SessionMetadata>,
    /// Metadata-only registry of large tool outputs produced in this session.
    pub session_artifacts: Vec<ArtifactRecord>,
    /// Turns in this session that ended `Failed`, persisted with the session
    /// so the reason survives the TUI closing.
    pub(crate) session_turn_outcomes: Vec<codewhale_engine::session_manager::SavedTurnOutcome>,
    /// Trust mode - allow access outside workspace
    pub trust_mode: bool,
    /// Translation mode — when enabled, the model is instructed to respond in
    /// the current locale and a post-hoc translation layer replaces any
    /// remaining English output before it reaches the user.
    pub translation_enabled: bool,
    /// Mini-window (pinned always-on-top) layout preferences, sourced from
    /// `[mini_window]` in config.toml at startup and mutated live by
    /// `/config mini_window.keep_*`. The renderer reads this instead of the
    /// parsed Config so runtime changes apply without a restart.
    pub(crate) mini_window: codewhale_runtime::config::MiniWindowConfig,
    /// What the bottom chrome shows. Sourced from `tui.status_items` in
    /// `~/.deepseek/config.toml` at startup; mutated live by `/statusline`.
    ///
    /// Read by [`crate::tui::ui::frame::info_segments`] for every segment of
    /// the metrics line, by `tideline_footer_from_app` for the posture bar's
    /// mode chip, and by `should_fetch_provider_balance` for the balance
    /// fetch. Every variant in the list paints exactly one of those; the
    /// items that painted nothing were retired in #5950 rather than left as
    /// toggles that lie.
    pub status_items: Vec<codewhale_runtime::config::StatusItem>,
    /// How much of the posture bar to paint (`tui.posture_bar`, #5950):
    /// full, compact, or hidden. Sourced from `config.toml` at startup and
    /// mutated live by `/config posture_bar`. `hidden` gives the row to the
    /// transcript; `compact` starts the bar's shed ladder past the clocks,
    /// counts and hints. `status_items` composes the row; this sizes it.
    pub posture_bar: codewhale_runtime::config::ChromeRowPreset,
    /// The same setting for the metrics line (`tui.metrics_line`, #5950).
    /// `compact` keeps the route, context, cost and balance and drops the
    /// telemetry and the help hint.
    pub metrics_line: codewhale_runtime::config::ChromeRowPreset,
    /// Plan state for tracking tasks
    pub plan_state: SharedPlanState,
    /// Todo list for the canonical `work_update` progress surface.
    pub todos: SharedTodoList,
    /// Durable runtime services exposed to model-visible task/automation tools.
    pub runtime_services: RuntimeToolServices,
    /// Latest bounded coordination receipt delivered by the engine. This is
    /// the same typed projection returned to headless inspection; the TUI does
    /// not parse tool text to reconstruct it.
    pub coordination_detail:
        Option<codewhale_engine::tools::subagent::CoordinationDetailProjection>,
    /// Last MCP manager/discovery snapshot shown in the UI.
    pub mcp_snapshot: Option<codewhale_engine::mcp::McpManagerSnapshot>,
    /// True while the engine-owned MCP boot connection pass is in flight.
    /// Configured rows render as connecting until its snapshot lands.
    pub mcp_initializing: bool,
    /// When that prediction was made. `None` while no prediction is live; a
    /// prediction older than
    /// [`MCP_BOOT_PREDICTION_HORIZON`](crate::tui::session_boot::MCP_BOOT_PREDICTION_HORIZON)
    /// is retired because the missing receipt is the answer (#7035).
    pub mcp_boot_predicted_at: Option<Instant>,
    /// Latest engine-owned MCP event generation applied to the UI.
    pub mcp_snapshot_generation: u64,
    /// The direct snapshot from a successful `/mcp` action supersedes any
    /// queued event at `mcp_snapshot_generation`, but not a later generation.
    pub mcp_snapshot_generation_invalidated: bool,
    /// Enabled servers that have not settled in the current boot pass.
    pub mcp_connecting: Vec<String>,
    pub mcp_announced_problems:
        std::collections::BTreeMap<String, crate::tui::session_boot::McpServerBootState>,
    /// Number of MCP servers declared in the user's config at app boot.
    /// Used by the footer chip (#502) so a count is visible even before
    /// the user runs `/mcp` for the first time. `0` hides the chip.
    pub mcp_configured_count: usize,
    /// Set after in-TUI MCP config edits because the engine caches its MCP pool.
    pub mcp_reload_required: bool,
    /// True between an accepted `/mcp` reload (or mutation that rebuilds the
    /// live pool) and the background pass's finished receipt, so completion
    /// can post exactly one summary.
    pub mcp_reload_in_flight: bool,
    /// Tool execution log
    pub tool_log: Vec<String>,
    /// Active skill to apply to next user message
    pub active_skill: Option<String>,
    /// Content-bound plugin authority carried with `active_skill`, when the
    /// selected skill came from a reviewed plugin bundle.
    pub active_skill_provenance: Option<codewhale_skills::SkillProvenance>,
    /// Cached (name, description) pairs from the skill registry.
    /// Populated once at startup and refreshed on install/uninstall so
    /// the slash menu can show skills without filesystem I/O on every keystroke.
    pub cached_skills: Vec<(String, String)>,
    /// Tool call cells by tool id (for cells already finalized in `history`).
    /// While a tool call is in flight inside `active_cell`, it is tracked by
    /// `active_tool_entries` instead and migrated here at flush time.
    pub tool_cells: HashMap<String, usize>,
    /// Full tool input/output keyed by history cell index.
    pub tool_details_by_cell: HashMap<usize, ToolDetailRecord>,
    /// Linked context references keyed by the visible user history cell that
    /// introduced them.
    pub context_references_by_cell: HashMap<usize, Vec<SessionContextReference>>,
    pub(crate) submit_rewrites_by_cell: HashMap<usize, String>,
    /// Session-wide context references persisted with saved sessions.
    pub session_context_references: Vec<SessionContextReference>,
    /// In-flight tool/exec group for the current turn. Mutated in place as
    /// parallel tool calls start and complete; flushed into `history` on
    /// `TurnComplete`.
    pub active_cell: Option<ActiveCell>,
    /// Revision counter for `active_cell`. Combined with `active_cell.revision`
    /// when feeding the transcript cache so cached lines for the synthetic
    /// active-cell row are invalidated on every mutation.
    pub active_cell_revision: u64,
    /// Pending tool details for entries that live inside `active_cell`.
    /// Keyed by tool id rather than cell index because the active cell's
    /// virtual index can shift (orphan completions push real cells in
    /// between). Migrated into `tool_details_by_cell` on flush.
    pub active_tool_details: HashMap<String, ToolDetailRecord>,
    /// Completion timestamps for entries still living inside `active_cell`.
    /// The transcript keeps completed entries until turn flush, but the
    /// sidebar can use these timestamps to let settled live rows expire.
    pub active_tool_entry_completed_at: HashMap<usize, Instant>,
    /// Mapping of exploring tool ids to `(entry index in active_cell, entry
    /// within ExploringCell)`. Used to update individual exploring entries
    /// when their tools complete.
    pub exploring_entries: HashMap<String, (usize, usize)>,
    /// Tool calls that should be ignored by the UI
    pub ignored_tool_calls: HashMap<String, serde_json::Value>,
    /// Last exec wait command shown (for duplicate suppression)
    pub last_exec_wait_command: Option<String>,
    /// Current streaming assistant cell
    pub streaming_message_index: Option<usize>,
    /// Provenance for append-only changes to the current streaming cell.
    /// Revisions are raw `history_revisions`; the widget maps them through its
    /// cache-key transform before handing the receipt to the transcript cache.
    pub(crate) streaming_source_receipt: Option<crate::tui::transcript::StreamingSourceReceipt>,
    /// True after a local cancel key has been handled and before the engine's
    /// authoritative TurnComplete arrives. Stream events already queued for
    /// the cancelled turn are ignored so text does not keep appearing after
    /// Ctrl+C/Esc returns focus to the composer.
    pub suppress_stream_events_until_turn_complete: bool,
    /// Index into `active_cell.entries` of the thinking entry currently being
    /// streamed. `None` when no thinking block is in flight. P2.3 routes
    /// thinking into the active cell so it groups visually with tool calls
    /// until the next assistant prose chunk flushes the group into history.
    pub streaming_thinking_active_entry: Option<usize>,
    pub(crate) pending_thinking_translation_cells: HashMap<u64, usize>,
    /// Instant of the last throttled active-cell revision bump for the
    /// in-flight thinking stream (#1620). Reasoning chunks arrive faster than
    /// the eye can read, and each bump invalidates the active cell's wrap
    /// cache, forcing a full re-wrap. We debounce intermediate bumps to a
    /// time window so high-frequency thinking deltas no longer trigger a
    /// re-render per character. `None` means "no bump since the last
    /// finalize" so the first chunk of a block always renders immediately.
    pub thinking_revision_last_bump_at: Option<Instant>,
    pub(super) thinking_read_window: super::thinking_checkpoint::ThinkingReadWindow,
    pub(crate) thinking_revision_owed: bool,
    /// Newline-gated streaming collector state.
    pub streaming_state: StreamingState,
    /// Live approximate output tokens for the current assistant stream.
    pub streaming_output_token_estimate: u64,
    /// Provider-billed prompt tokens from the most recent parent model call
    /// (per-step `TurnUsage`). The context meter takes the max of this and
    /// the local estimate — the same rule the auto-compaction trigger uses —
    /// so the two can never disagree about pressure (#5577). Cleared when
    /// compaction rewrites history, since the receipt describes the
    /// pre-compaction context.
    pub last_billed_input_tokens: Option<u32>,
    /// Last successful compaction, so `/context` and the inspector can name
    /// the path and the last-round floor instead of looking empty.
    pub last_compaction: Option<codewhale_engine::compaction::LastCompactionSnapshot>,
    /// Accumulated reasoning text
    pub reasoning_buffer: String,
    /// Live reasoning header extracted from bold text
    pub reasoning_header: Option<String>,
    /// Last completed reasoning block
    pub last_reasoning: Option<String>,
    /// Tool calls captured for the pending assistant message
    pub pending_tool_uses: Vec<ContentBlock>,
    /// One-line permission receipts (`tool_id`, text) for decisions nobody
    /// was prompted for, held until that tool's card completes so the note
    /// lands directly under the card instead of splitting a running tool run.
    pub pending_gate_receipts: Vec<(String, String)>,
    /// Permission receipts for child (sub-agent) tool calls, keyed by agent
    /// id then `(tool_id, text)`, rendered under the matching tool card when
    /// that child is focused. Session-resident only.
    pub child_gate_receipts: std::collections::HashMap<String, Vec<(String, String)>>,
    pub auto_review_blocked_receipts:
        Vec<codewhale_engine::core::authority::auto_review::AutoReviewBlockedAction>,
    /// User messages queued while a turn is running
    pub queued_messages: VecDeque<QueuedMessage>,
    pub held_restored_queue: usize,
    /// Draft queued message being edited
    pub queued_draft: Option<QueuedMessage>,
    pub queued_draft_was_held: bool,
    /// Steers accepted by the steer channel but not yet seen in the engine's
    /// record. Rendered through the "sending into turn" preview bucket;
    /// promoted to a transcript cell by
    /// `apply_engine_session_projection`, or queued as a follow-up by
    /// `TurnComplete` when the turn ended without them (#6190, #6297).
    pub inflight_steers: VecDeque<InflightSteer>,
    pub claimed_steer_indices: std::collections::BTreeSet<usize>,
    /// Start time for current turn
    pub turn_started_at: Option<Instant>,
    /// Most recent engine event observed for the current turn. This is
    /// separate from `turn_started_at` because the latter drives elapsed-time
    /// UI and must not be reset during long but healthy turns.
    pub turn_last_activity_at: Option<Instant>,
    /// Sum of completed turn durations for this `App` instance (#448
    /// follow-up). Drives the footer's `worked Nh Mm` chip so the
    /// label reflects actual model work, not wall-clock since launch.
    /// Incremented on `TurnComplete` from the elapsed time of the
    /// just-finished turn. Resets per launch.
    pub cumulative_turn_duration: std::time::Duration,
    /// Session metrics strip accumulators (model-call/tool timings, TTFT,
    /// throughput). Sourced only from engine events; see
    /// [`crate::tui::session_metrics`].
    pub session_metrics: crate::tui::session_metrics::SessionMetrics,
    /// DeepSeek account balance, refreshed once per turn completion.
    /// Shared cell updated by background fetch tasks; read lock in the UI thread.
    pub balance_cell:
        std::sync::Arc<std::sync::Mutex<Option<codewhale_engine::pricing::BalanceInfo>>>,
    /// The route `balance_cell` belongs to (provider, endpoint, key
    /// fingerprint). A route change swaps in a fresh cell; see
    /// `provider_routes::balance_cell_for_route`.
    pub balance_route: Option<String>,
    /// Shared cell for async fleet-profile model-draft delivery. A background
    /// task fills it (model label + drafted profile or a failure reason) so
    /// the drafting network call never parks the event loop (#3757 review).
    #[allow(clippy::type_complexity)]
    /// Monotonic generation for model-draft requests. Bumped on each draft
    /// request and each setup/fleet wizard open, so a draft that lands after
    /// a superseding request or a wizard reopen is dropped rather than
    /// installed into the wrong (or a stale) wizard instance.
    pub draft_gen: std::sync::Arc<std::sync::atomic::AtomicU64>,
    #[allow(clippy::type_complexity)]
    pub fleet_draft_cell: std::sync::Arc<
        std::sync::Mutex<
            Option<(
                u64,
                String,
                // The `(provider, model)` route the operator picked when they
                // pressed `m` (#4093). Carried alongside the async draft so the
                // ratified profile keeps the picked cross-provider route even if
                // the model draft (which is always `provider: None`) omitted or
                // changed it. `None` for an `inherit` pick.
                Option<(String, String)>,
                // The reasoning tier selected when the operator pressed `m`
                // (#4137). `None` means inherit.
                Option<String>,
                Result<Box<codewhale_engine::fleet::profile::FleetProfileDraft>, String>,
            )>,
        >,
    >,
    /// Shared cell for async constitution model-draft delivery (same pattern
    /// as `fleet_draft_cell`, so the drafting network call never parks the
    /// event loop).
    #[allow(clippy::type_complexity)]
    pub constitution_draft_cell: std::sync::Arc<
        std::sync::Mutex<
            Option<(
                u64,
                String,
                codewhale_localization::Locale,
                Result<Box<codewhale_config::UserConstitution>, String>,
            )>,
        >,
    >,
    /// Discovery, registration and the browser callback all run in the
    /// background. Esc or dropping the app cancels the entire operation.
    pub(crate) mcp_login: Option<PendingMcpLogin>,
    /// `/mcp retry` requests still waiting on the engine, one per server.
    pub(crate) mcp_retries: Vec<PendingMcpRetry>,
    /// Server whose OAuth login just stored credentials; the event loop
    /// retries that one server instead of asking for a full reload.
    pub(crate) mcp_login_reconnect: Option<String>,
    /// Shared cell for async prompt suggestion delivery from background task.
    pub prompt_suggestion_cell: std::sync::Arc<std::sync::Mutex<Option<(u64, String)>>>,
    /// Tracks whether the initial balance fetch has been attempted for this session.
    pub balance_initiated: bool,
    /// Timestamp of the last balance fetch, used to debounce rapid requests.
    pub last_balance_fetch: Option<std::time::Instant>,
    /// Current runtime turn id (if known).
    pub runtime_turn_id: Option<String>,
    /// Current runtime turn status (if known).
    pub runtime_turn_status: Option<String>,
    /// Monotonic turn counter for stable user-facing labels (#3030).
    /// Incremented each time a new turn starts; displayed as "Turn N".
    pub turn_counter: u64,
    /// When the UI accepted a user message but has not observed `TurnStarted` yet.
    pub dispatch_started_at: Option<Instant>,

    /// Cached git context snapshot for the footer.
    pub workspace_context: Option<String>,
    /// Cached linked-worktree identity, refreshed with the branch off the draw path.
    pub workspace_is_linked_worktree: bool,
    /// Shared cell for async git context updates (#399 S1).
    pub workspace_context_cell: std::sync::Arc<
        std::sync::Mutex<Option<crate::tui::workspace_context::WorkspaceContextSnapshot>>,
    >,
    /// Timestamp for cached workspace context.
    pub workspace_context_refreshed_at: Option<Instant>,
    /// Cached size of the memory file, formatted for the Session sidebar.
    ///
    /// Rendered every frame the Session/Context panel is visible, so the
    /// `stat` behind it is refreshed on the workspace-context TTL tick
    /// instead of inside the draw closure (#3908) — tens of ms per frame on
    /// NFS/SSHFS/cloud-synced homes otherwise.
    pub memory_size_hint: Option<String>,
    /// The workspace notes (`/note`), refreshed with the workspace context
    /// off the render path; the dock's NOTES view lists them (#6565).
    pub workspace_notes: Vec<String>,
    /// Cached background tasks for sidebar rendering.
    pub task_panel: Vec<TaskPanelEntry>,
    pub live_shell_previews: HashMap<String, String>,
    pub task_panel_session_id: Option<String>,
    pub task_panel_unavailable: bool,
    /// Live scheduled-work projection for the activity band
    /// (AUTOMATION-VISIBILITY-SPEC §2.1), refreshed on the task-panel cadence
    /// by `refresh_automation_panel`. The band reads it;
    /// `background_indicator` never learns about automations.
    pub automation_panel: crate::tui::automation_panel::AutomationPanelState,
    /// The automation store scan in flight for `automation_panel`, if any.
    /// The scan reads every definition and run file, so it runs on a
    /// blocking thread and the tick folds it once it has finished — the
    /// async UI loop never parks behind the automation store's disk.
    pub automation_scan:
        Option<tokio::task::JoinHandle<crate::tui::automation_panel::AutomationScan>>,
    /// Session-local quieting and command detectors for event-driven tips.
    pub behavioral_tips: crate::tui::behavioral_tips::BehavioralTipState,
    /// Footer-hint use counts, hydrated from `Settings` at startup and
    /// bumped by `App::note_footer_hint_used`. The posture bar reads this
    /// every frame, so the counts live here rather than behind a
    /// settings-file read.
    pub footer_hint_uses: std::collections::BTreeMap<String, u8>,
    /// Every workflow run this session is showing, in start order, one state
    /// per run id (#4121). The workbar under the composer paints one row per
    /// run; the transcript gets only each run's start and finish lines.
    /// Settled runs stay until a later turn starts with nothing still running.
    pub workflow_runs: Vec<crate::tui::widgets::workflow_panel::WorkflowPanel>,
    /// Wall-clock time when this TUI session started. Used by the Work
    /// sidebar projection to hide completed durable tasks that finished
    /// before the current session (bug #1913).
    pub session_started_at: chrono::DateTime<chrono::Utc>,
    /// Whether the UI needs to be redrawn.
    pub needs_redraw: bool,
    /// A fleet mutation (`/fleet add|remove`, ⇧F, auto-enroll) landed on
    /// disk since the engine last received its roster. The event loop
    /// flushes it through `Op::SetFleetRoster` (`sync_fleet_roster`).
    pub fleet_roster_stale: bool,
    /// When true, the next draw will be a full repaint (terminal clear +
    /// all cells redrawn) instead of a ratatui incremental diff. Used by
    /// theme switches where the diff engine may miss color-only changes
    /// in sidebar cells that were previously rendered with palette constants.
    pub force_next_full_repaint: bool,
    /// When the current thinking block started (for duration tracking).
    pub thinking_started_at: Option<Instant>,
    /// Whether context compaction is currently in progress.
    pub is_compacting: bool,
    /// Typed identity retained from CompactionStarted until its matching
    /// CompactionCompleted/CompactionFailed event.
    pub(crate) active_compaction: Option<ActiveCompaction>,
    /// A manual compaction op accepted by the UI but waiting for the engine to
    /// finish the active turn and emit CompactionStarted.
    pub(crate) manual_compaction_queued: bool,
    /// Stable identity allocated before the manual request enters the engine
    /// mailbox, retained so Ctrl+C/Esc can cancel that exact queued pass.
    pub(crate) manual_compaction_id: Option<String>,
    /// A manual compaction request that found the bounded engine mailbox full.
    /// The event loop retries the send once a slot frees; any compaction that
    /// starts or settles in the meantime supersedes it. Inner value is the
    /// requested focus.
    pub(crate) deferred_manual_compaction: Option<Option<String>>,
    /// Whether context purge is currently in progress.
    pub is_purging: bool,
    pub context_drop_notice: Option<(u64, Instant)>,
    /// Set when the user scrolls up/down during a streaming turn so subsequent
    /// streamed chunks don't yank the view back to the live tail. Cleared
    /// when the user explicitly returns to bottom or the turn completes.
    pub user_scrolled_during_stream: bool,
    /// Timestamp of the last user message send (for brief visual feedback).
    pub last_send_at: Option<Instant>,
    /// Most recent user prompt accepted for an active engine turn. Ctrl+C can
    /// restore this into an empty composer after cancelling that turn.
    pub last_submitted_prompt: Option<String>,
    /// The dispatched message of the turn in flight, until that turn ends.
    /// A credential rejection the engine marks unsent hands it back (#6566).
    pub unanswered_submission: Option<UnansweredSubmission>,
    /// Startup prompt should be submitted automatically after the engine is ready.
    pub auto_submit_initial_input: bool,
    /// Two-tap quit confirmation. When set, a prior Ctrl+C in idle state has
    /// armed the quit shortcut; a second Ctrl+C before this `Instant` exits
    /// the app, while expiry silently re-arms the prompt for next time.
    /// Stays `None` while a turn is in flight or a modal/picker is open so
    /// Ctrl+C keeps its current "interrupt this turn" semantics in those
    /// states. See [`App::arm_quit`] / [`App::quit_is_armed`].
    pub quit_armed_until: Option<Instant>,

    // === Prefix-Cache Stability Tracking ===
    /// Number of times the prefix (system prompt + tool specs) has changed.
    pub prefix_change_count: u64,
    /// Total number of prefix stability checks performed.
    pub prefix_checks_total: u64,
    /// Current prefix stability percentage, if known.
    pub prefix_stability_pct: Option<u32>,
    /// Description of the last prefix change, if any.
    pub last_prefix_change_desc: Option<String>,
    /// Current pinned prefix combined hash (SHA-256, 64 hex chars).
    /// Updated per-turn via PrefixCacheChange events; surfaced by
    /// `/cache stats` for cache-hit debugging.
    pub last_pinned_prefix_hash: Option<String>,
    /// Why the current KV-cache prefix pin exists (`initial`/`resume`/`change:*`).
    pub prefix_pin_reason: Option<String>,
    /// Explanation of the most recent expected cache miss.
    pub prefix_last_miss_reason: Option<String>,
    /// Undeclared prefix drifts this session (should stay 0 after the fix).
    pub prefix_drift_count: u64,
    /// `<context_update>` snapshots appended this session.
    pub prefix_context_updates: u64,

    // === Transcript filtering (#397) ===
    /// Transcript cells the user has collapsed (hidden from view).
    /// Stores **original** virtual cell indices (pre-filtering).
    pub collapsed_cells: HashSet<usize>,
    /// Explicit expand/collapse intents for transcript cells, keyed by
    /// **original** virtual cell index. Space preserves a visible preview;
    /// context-menu Hide uses `collapsed_cells` instead.
    ///
    /// An absent index means the user has not touched that cell, so the
    /// thinking display preferences decide it; other cells start expanded.
    /// A present index is absolute, so
    /// changing `verbose` or `thinking_default_expanded` afterwards leaves
    /// the user's own choice alone (#5847).
    pub cell_folds: HashMap<usize, TranscriptFold>,
    /// Mapping from filtered cell index → original virtual index.
    /// Populated during `ChatWidget::new` by filtering out collapsed cells.
    /// Used by `build_context_menu_entries` to convert line-meta indices
    /// back to original indices for the `HideCell` / `ShowCell` actions.
    pub collapsed_cell_map: Vec<usize>,

    /// Whether `/edit` has loaded the last user message into the composer and
    /// the next submit should replace (not append to) the last exchange.
    pub edit_in_progress: bool,

    /// Whether the config has an enabled `[lsp]` table.
    pub lsp_enabled: bool,
    pub lsp_config: Option<codewhale_lsp::LspConfig>,
    /// Current-turn LSP repair-loop summary for Ctrl-O Turn Inspector (#4107).
    pub lsp_repair: LspRepairState,
    /// Derived title for the current session shown in the composer border.
    /// Updated when `EngineEvent::SessionUpdated` fires or a saved session is loaded.
    pub session_title: Option<String>,

    /// User-configured tab/window title for the current session, shown as
    /// `[title] …` in front of the terminal window title. Set with the
    /// `/title` command and persisted on the saved session; distinct from
    /// [`session_title`](Self::session_title), which is the session *name*
    /// shown in the composer border and session picker.
    pub window_title: Option<String>,
    pub composer_color: Option<String>,
    pub fleet_coordination_mode: bool,
    pub fleet_board: LiveFleetBoardState,
    /// Default tab/window title from the `title` config key (or a profile
    /// overlay). Used when the current session has no explicit
    /// [`window_title`](Self::window_title).
    pub title_default: Option<String>,

    /// Post-turn receipt rendered as transient composer chrome.
    /// Set when a turn completes; cleared when a new turn starts or after expiry.
    pub receipt_text: Option<String>,
    pub receipt_started_at: Option<Instant>,
    /// Tool evidence collected during the current turn for the receipt.
    pub tool_evidence: Vec<ToolEvidence>,
}

pub(crate) struct ToolRunCache {
    /// Bumped each time the projection below is rebuilt, so anything derived
    /// from it (the collapsed-row mapping) can tell it is stale without
    /// re-deriving the key.
    pub(crate) generation: u64,
    pub(crate) filtered: FilteredProjection,
    pub(crate) history_version: u64,
    pub(crate) active_cell_revision: u64,
    pub(crate) active_len: usize,
    pub(crate) threshold: usize,
    pub(crate) mode: ToolCollapseMode,
    pub(crate) calm_mode: bool,
    pub(crate) locale: Locale,
    #[cfg(test)]
    pub(crate) projection_builds: usize,
    pub(crate) history_len: usize,
    pub(crate) expanded_runs: HashSet<usize>,
    pub(crate) open_tail: bool,
    pub(crate) open_turn_user_index: Option<usize>,
    pub(crate) echoed_queued_users: usize,
    pub(crate) turn_durations_revision: u64,
    pub(crate) summaries: HashMap<usize, (HistoryCell, u64)>,
    pub(crate) hidden_indices: HashSet<usize>,
    pub(crate) superseded_todos: HashSet<usize>,
}

/// The collapsed transcript path's rendered-row -> original-index mapping.
///
/// Which rows survive filtering depends only on the tool-run projection and
/// the user's hidden cells, never on cell revisions, so it is computed once
/// per change of either instead of once per frame with a hash lookup per
/// history cell (#6652). Revisions are still read fresh every frame.
#[derive(Default)]
pub(crate) struct FilteredProjection {
    /// `ToolRunCache::generation` this mapping was built for.
    built_for: Option<u64>,
    collapsed_cells: HashSet<usize>,
    /// Rendered position -> original virtual index.
    pub(crate) original: Vec<usize>,
    /// Rendered positions that show a collapsed-run summary instead of the
    /// cell at their original index.
    pub(crate) summary_slots: Vec<usize>,
}

impl ToolRunCache {
    /// Refresh [`FilteredProjection`] unless it already matches the current
    /// projection and `collapsed_cells`. `rows` is committed plus active.
    pub(crate) fn refresh_filtered(&mut self, rows: usize, collapsed_cells: &HashSet<usize>) {
        if self.filtered.built_for == Some(self.generation)
            && self.filtered.collapsed_cells == *collapsed_cells
        {
            return;
        }
        self.filtered.original.clear();
        self.filtered.summary_slots.clear();
        for index in 0..rows {
            if self.superseded_todos.contains(&index)
                || collapsed_cells.contains(&index)
                || self.hidden_indices.contains(&index)
            {
                continue;
            }
            if self.summaries.contains_key(&index) {
                self.filtered
                    .summary_slots
                    .push(self.filtered.original.len());
            }
            self.filtered.original.push(index);
        }
        self.filtered.collapsed_cells.clone_from(collapsed_cells);
        self.filtered.built_for = Some(self.generation);
    }
}

impl Default for ToolRunCache {
    fn default() -> Self {
        Self {
            generation: 0,
            filtered: FilteredProjection::default(),
            history_version: u64::MAX,
            active_cell_revision: u64::MAX,
            active_len: usize::MAX,
            threshold: usize::MAX,
            mode: ToolCollapseMode::Expanded,
            calm_mode: false,
            locale: Locale::En,
            #[cfg(test)]
            projection_builds: 0,
            history_len: usize::MAX,
            expanded_runs: HashSet::new(),
            open_tail: false,
            open_turn_user_index: None,
            echoed_queued_users: 0,
            turn_durations_revision: u64::MAX,
            summaries: HashMap::new(),
            hidden_indices: HashSet::new(),
            superseded_todos: HashSet::new(),
        }
    }
}

// === Deref to ComposerState for backward compat ===

impl std::ops::Deref for App {
    type Target = ComposerState;
    fn deref(&self) -> &Self::Target {
        &self.composer
    }
}

impl std::ops::DerefMut for App {
    fn deref_mut(&mut self) -> &mut Self::Target {
        &mut self.composer
    }
}

// === App State ===

pub(crate) fn default_composer_arrows_scroll(use_mouse_capture: bool) -> bool {
    default_composer_arrows_scroll_for_platform(use_mouse_capture, cfg!(windows))
}

fn default_composer_arrows_scroll_for_platform(use_mouse_capture: bool, _is_windows: bool) -> bool {
    !use_mouse_capture
}

impl App {
    /// The durable task manager this host currently owns.
    ///
    /// This is the one slot every consumer reads. A session switch can adopt
    /// another Runtime store, which replaces the manager; a handle captured at
    /// launch would then describe a store this host no longer holds, and its
    /// admission is closed. `None` means this host is between managers — after
    /// a failed adoption, before exit — and callers must treat that as "no task
    /// work is available right now" rather than as an error.
    #[must_use]
    pub fn task_manager(&self) -> Option<crate::task_manager::SharedTaskManager> {
        self.runtime_services.task_manager.clone()
    }

    /// Start or end an MCP boot prediction, stamping when it starts.
    ///
    /// Every writer of [`App::mcp_initializing`] goes through here so a
    /// prediction always carries its own age; a bare flag could outlive the
    /// pass it describes (#7035).
    pub fn set_mcp_boot_initializing(&mut self, initializing: bool) {
        self.mcp_initializing = initializing;
        // Progress events re-assert the prediction on every batch; only a
        // genuine stop→start restarts its clock, or a talkative pass that
        // never finishes would keep the guess alive forever.
        self.mcp_boot_predicted_at = match (initializing, self.mcp_boot_predicted_at) {
            (true, Some(stamp)) => Some(stamp),
            (true, None) => Some(Instant::now()),
            (false, _) => None,
        };
    }

    /// True while the boot prediction is still worth painting.
    #[must_use]
    pub fn mcp_boot_initializing(&self) -> bool {
        self.mcp_boot_initializing_at(Instant::now())
    }

    #[must_use]
    pub(crate) fn mcp_boot_initializing_at(&self, now: Instant) -> bool {
        self.mcp_initializing
            && self.mcp_boot_predicted_at.is_some_and(|predicted_at| {
                now.saturating_duration_since(predicted_at)
                    < crate::tui::session_boot::MCP_BOOT_PREDICTION_HORIZON
            })
    }

    /// Time until a live boot prediction reaches its horizon, so the event loop
    /// wakes to retire it rather than waiting for unrelated input (#7035).
    #[must_use]
    pub fn mcp_boot_prediction_due_in(&self, now: Instant) -> Option<Duration> {
        let predicted_at = self.mcp_boot_predicted_at?;
        self.mcp_initializing.then(|| {
            crate::tui::session_boot::MCP_BOOT_PREDICTION_HORIZON
                .saturating_sub(now.saturating_duration_since(predicted_at))
        })
    }

    /// Retire a prediction whose receipt never arrived, and repaint once so the
    /// stale rows leave the screen instead of waiting for the next event.
    pub fn settle_stale_mcp_boot_prediction(&mut self) {
        self.settle_stale_mcp_boot_prediction_at(Instant::now());
    }

    pub(crate) fn settle_stale_mcp_boot_prediction_at(&mut self, now: Instant) {
        if !self.mcp_initializing || self.mcp_boot_initializing_at(now) {
            return;
        }
        self.mcp_initializing = false;
        self.mcp_boot_predicted_at = None;
        self.mcp_connecting.clear();
        self.needs_redraw = true;
    }

    pub(crate) fn start_local_ollama_probe(&mut self, config: &Config, requested: bool) -> bool {
        if !self.should_adopt_live_local_ollama() {
            return false;
        }
        if let Some(probe) = self.local_ollama_probe.as_mut()
            && !probe.task.is_finished()
        {
            probe.requested |= requested;
            return true;
        }
        self.local_ollama_probe =
            codewhale_engine::local_ollama::spawn_local_ollama_adoption_probe(config, true)
                .map(|task| LocalOllamaProbe { task, requested });
        self.local_ollama_probe.is_some()
    }

    pub(crate) fn should_adopt_live_local_ollama(&mut self) -> bool {
        let picker_interacted = self.view_stack.provider_picker_interacted();
        if self.api_provider == ProviderKind::Ollama {
            return self.provider_identity_for_persistence() == "ollama"
                && codewhale_runtime::config::is_unresolved_local_ollama_model(&self.model)
                && !self.is_loading
                && !picker_interacted
                && self.view_stack.top_kind() != Some(ModalKind::ModelPicker);
        }
        codewhale_engine::local_ollama::should_adopt_live_local_ollama(
            self.startup_route_configured,
            self.api_provider,
            picker_interacted,
            self.onboarding_needs_api_key || self.onboarding_missing_key_recovery,
        )
    }

    /// A retained roster remains readable only in its owning conversation.
    pub(crate) fn current_agent_roster(&self) -> &[codewhale_engine::agent_roster::AgentRosterRow] {
        if self
            .current_session_id
            .as_deref()
            .is_some_and(|session_id| {
                !session_id.is_empty()
                    && self.agent_roster_session_id.as_deref() == Some(session_id)
            })
        {
            &self.agent_roster
        } else {
            &[]
        }
    }

    /// Who owns the keyboard right now.
    ///
    /// The single derivation of [`Focus`], mirroring the order in which the
    /// event loop actually offers a key to each surface. Shell bindings ask
    /// this; only genuine composer *editing* keys may ask whether the
    /// composer has text.
    #[must_use]
    pub fn focus(&self) -> Focus {
        if self.redaction_gate && self.onboarding == OnboardingState::None {
            return Focus::RedactionGate;
        }
        if let Some(kind) = self.view_stack.top_kind() {
            return Focus::Modal(kind);
        }
        if self.onboarding != OnboardingState::None {
            return Focus::Onboarding;
        }
        if self.launch.visible {
            return Focus::Launch;
        }
        if self.work_surface.focused {
            if self.work_surface.panel == crate::tui::work_surface::RailPanel::Terminal {
                return Focus::TerminalPanel;
            }
            return Focus::Panel;
        }
        Focus::Composer
    }

    /// Persist the pending session route as the explicit choice (`/fleet save`,
    /// `/fleet save-as`, `/model save-default`). Returns the receipt
    /// message naming the exact file written — or an error message when the
    /// write failed. Nothing is ever written without this explicit call.
    pub fn apply_route_save_choice(
        &mut self,
        choice: crate::tui::views::route_save_prompt::RouteSaveChoice,
    ) -> String {
        use crate::tui::views::route_save_prompt::RouteSaveChoice;
        use codewhale_engine::fleet::store::{FleetFile, FleetOperator, save_fleet, set_selected};
        let locale = self.ui_locale;
        let Some(pending) = self.pending_route_save.take() else {
            return tr(locale, MessageId::RouteSaveNothingPending).into_owned();
        };
        let route = format!("{}/{}", pending.provider_identity, pending.model);
        match choice {
            RouteSaveChoice::UpdateFleet => {
                let Some((name, scope)) = pending.fleet.clone() else {
                    return tr(locale, MessageId::RouteSaveNoTeamSelected).into_owned();
                };
                match codewhale_engine::fleet::store::load_fleet_in_scope(
                    &name,
                    scope,
                    &self.workspace,
                ) {
                    Ok((mut fleet, _source_path)) => {
                        fleet.operator = Some(FleetOperator {
                            provider: pending.provider_identity.clone(),
                            model: pending.model.clone(),
                            reasoning: fleet.operator.as_ref().and_then(|op| op.reasoning.clone()),
                        });
                        match save_fleet(&fleet, scope, &self.workspace) {
                            Ok(path) => tr(locale, MessageId::RouteSaveTeamUpdated)
                                .replace("{name}", &fleet.name)
                                .replace("{route}", &route)
                                .replace("{path}", &path.display().to_string()),
                            Err(err) => tr(locale, MessageId::RouteSaveTeamUpdateFailed)
                                .replace("{error}", &err.to_string()),
                        }
                    }
                    Err(err) => tr(locale, MessageId::RouteSaveTeamUpdateFailedMoved)
                        .replace("{error}", &err.to_string()),
                }
            }
            RouteSaveChoice::SaveAsNewFleet => {
                let display = format!(
                    "{} {}",
                    codewhale_config::ProviderKind::parse(&pending.provider_identity)
                        .map(|p| p.provider().display_name().to_string())
                        .unwrap_or_else(|| pending.provider_identity.clone()),
                    pending.model
                );
                let Ok(mut fleet) = FleetFile::new(
                    display.clone(),
                    Some("Saved from a session route choice.".to_string()),
                ) else {
                    return tr(locale, MessageId::RouteSaveTeamCreateFailed).into_owned();
                };
                fleet.operator = Some(FleetOperator {
                    provider: pending.provider_identity.clone(),
                    model: pending.model.clone(),
                    reasoning: None,
                });
                match save_fleet(
                    &fleet,
                    codewhale_engine::fleet::store::FleetScope::Personal,
                    &self.workspace,
                ) {
                    Ok(path) => {
                        let selected_note = match set_selected(
                            &display,
                            codewhale_engine::fleet::store::FleetScope::Personal,
                            &self.workspace,
                        ) {
                            Ok(sel_path) => tr(locale, MessageId::RouteSaveSelectedNote)
                                .replace("{path}", &sel_path.display().to_string()),
                            Err(err) => tr(locale, MessageId::RouteSaveSelectionFailedNote)
                                .replace("{error}", &err.to_string()),
                        };
                        tr(locale, MessageId::RouteSaveSavedAsNewTeam)
                            .replace("{route}", &route)
                            .replace("{name}", &display)
                            .replace("{path}", &path.display().to_string())
                            .replace("{note}", &selected_note)
                    }
                    Err(err) => {
                        tr(locale, MessageId::RouteSaveFailed).replace("{error}", &err.to_string())
                    }
                }
            }
            RouteSaveChoice::SaveAsDefault => {
                let active_model = if self.auto_model { "auto" } else { &self.model };
                if (pending.provider_identity != self.provider_identity_for_persistence()
                    && Some(pending.provider_identity.as_str())
                        != self.provider_id_for_persistence())
                    || pending.model != active_model
                {
                    return tr(locale, MessageId::RouteSaveRouteNoLongerActive).into_owned();
                }
                let identity = match self.admitted_provider_identity() {
                    Ok(identity) => identity,
                    Err(error) => {
                        return tr(locale, MessageId::RouteSaveFailed)
                            .replace("{error}", &error.to_string());
                    }
                };
                persist_route_as_startup_default(locale, identity, &pending.model)
            }
        }
    }

    /// Persist the live route with a typed failure for onboarding, whose next
    /// transition depends on knowing that the restart route actually landed.
    pub(crate) fn try_save_live_route_as_startup_default(&mut self) -> anyhow::Result<String> {
        let provider_identity = self.provider_identity_for_persistence().to_string();
        let model = if self.auto_model {
            "auto".to_string()
        } else {
            self.model.clone()
        };
        try_persist_route_as_startup_default(
            self.admitted_provider_identity()
                .map_err(anyhow::Error::msg)?,
            &model,
        )?;
        // Resolve the prompt only after the write lands. If persistence fails,
        // keep the retry available instead of discarding the operator's route.
        self.pending_route_save = None;
        Ok(self
            .tr(MessageId::RouteSaveRememberedDefault)
            .replace("{route}", &format!("{provider_identity}/{model}")))
    }

    /// Record that the live session route changed to `provider_identity` /
    /// `model`. The change is temporary until the user explicitly chooses how
    /// to save it; nothing is written here.
    pub fn note_session_route_change(&mut self, provider_identity: &str, model: &str) {
        let fleet = codewhale_engine::fleet::store::selected_fleet(&self.workspace)
            .map(|sel| (sel.name, sel.scope));
        self.pending_route_save = Some(PendingRouteSave {
            provider_identity: provider_identity.to_string(),
            model: model.to_string(),
            fleet,
        });
    }

    /// One truthful chip for cumulative session cost surfaces.
    ///
    /// Session history wins over the *current* route: switching to an OAuth or
    /// local route must not hide spend already accrued on a metered route, and
    /// an unpriced turn turns a displayed amount into a subtotal rather than a
    /// complete total.
    #[must_use]
    pub fn cumulative_usage_chip(&self) -> codewhale_engine::route_billing::UsageChip {
        use codewhale_engine::pricing::UnpricedReason;
        let displayed = self.displayed_session_cost_for_currency(self.cost_currency);
        let (priced, unpriced) = match self.cost_display_currency(self.cost_currency) {
            CostCurrency::Usd => (
                self.session.cost_priced_turns,
                self.session.cost_unpriced_turns,
            ),
            CostCurrency::Cny => (
                self.session.cost_cny_priced_turns,
                self.session.cost_cny_unpriced_turns,
            ),
        };
        let saved_reasons = match self.cost_display_currency(self.cost_currency) {
            CostCurrency::Usd => &self.session.cost_unpriced_reasons,
            CostCurrency::Cny => &self.session.cost_cny_unpriced_reasons,
        };
        let mut reasons: Vec<_> = saved_reasons
            .iter()
            .map(|reason| UnpricedReason::from_label(reason))
            .collect();
        if (self.session.cost_coverage_unknown_legacy || reasons.is_empty())
            && !reasons.contains(&UnpricedReason::UnrecordedCoverage)
        {
            reasons.push(UnpricedReason::UnrecordedCoverage);
        }
        if self.session.cost_coverage_unknown_legacy {
            return if displayed.is_finite() && displayed > 0.0 {
                codewhale_engine::route_billing::UsageChip::PricedSubtotal {
                    amount: self.format_cost_amount(displayed),
                    legacy: true,
                    reasons,
                }
            } else {
                codewhale_engine::route_billing::UsageChip::Unknown(reasons)
            };
        }
        if unpriced > 0 {
            return if displayed.is_finite() && displayed > 0.0 {
                codewhale_engine::route_billing::UsageChip::PricedSubtotal {
                    amount: self.format_cost_amount(displayed),
                    legacy: false,
                    reasons,
                }
            } else {
                codewhale_engine::route_billing::UsageChip::Unknown(reasons)
            };
        }
        if priced > 0 {
            return if displayed.is_finite() && displayed > 0.0 {
                codewhale_engine::route_billing::UsageChip::Money(
                    self.format_cost_amount(displayed),
                )
            } else {
                codewhale_engine::route_billing::UsageChip::Hidden
            };
        }
        codewhale_engine::route_billing::usage_chip(
            self.billing_presentation,
            self.api_provider,
            &self.model,
            displayed,
            self.cost_display_currency(self.cost_currency),
            None,
        )
    }

    /// Record that the session is now using `provider` / `model`, so the
    /// picker's recent section reflects it before any session is saved.
    pub fn note_route_used(&mut self, provider: &str, model: &str) {
        if let Ok(mut usage) = self.route_usage.write() {
            usage.record(provider, model, chrono::Utc::now());
        }
    }

    /// Advance and return the model-draft generation. Call when a draft is
    /// requested or a setup/fleet wizard opens; a spawned draft that captured
    /// an older generation is dropped on delivery.
    pub fn next_draft_gen(&self) -> u64 {
        self.draft_gen
            .fetch_add(1, std::sync::atomic::Ordering::SeqCst)
            + 1
    }

    /// The current model-draft generation (delivery compares against this).
    #[must_use]
    pub fn current_draft_gen(&self) -> u64 {
        self.draft_gen.load(std::sync::atomic::Ordering::SeqCst)
    }

    /// Cap on the session turn-cache history. Holds enough turns to debug a long
    /// session without being so large the on-screen `/cache` table wraps.
    pub const TURN_CACHE_HISTORY_CAP: usize = 50;

    /// Append a per-turn cache-telemetry record, trimming the oldest entry once
    /// the ring exceeds [`Self::TURN_CACHE_HISTORY_CAP`].
    pub fn push_turn_cache_record(&mut self, record: TurnCacheRecord) {
        self.session.turn_cache_history.push_back(record);
        while self.session.turn_cache_history.len() > Self::TURN_CACHE_HISTORY_CAP {
            self.session.turn_cache_history.pop_front();
        }
    }

    pub(crate) fn clear_model_scoped_telemetry(&mut self) {
        self.session.last_prompt_tokens = None;
        self.last_billed_input_tokens = None;
        self.clear_context_pressure_sticky_status();
        self.session.last_completion_tokens = None;
        self.session.last_prompt_cache_hit_tokens = None;
        self.session.last_prompt_cache_miss_tokens = None;
        self.session.last_reasoning_replay_tokens = None;
        self.session.turn_cache_history.clear();
        self.pending_turn_route = None;
        self.pending_auto_route_receipt = None;
        self.active_turn = None;
        self.last_effective_model = None;
        self.last_effective_budget = None;
        self.last_effective_provider = None;
        self.last_effective_provider_identity = None;
        self.last_auto_route_receipt = None;
        self.last_pinned_prefix_hash = None;
        self.prefix_pin_reason = None;
        self.prefix_last_miss_reason = None;
        self.prefix_drift_count = 0;
        self.prefix_context_updates = 0;
    }

    /// Invalidate facts that were accepted under the previous reasoning
    /// request.
    ///
    /// A fixed model keeps the same concrete route when its reasoning tier
    /// changes, so only its effective-reasoning receipt becomes stale. Under
    /// Auto, reasoning is one of the classifier inputs; the previous concrete
    /// provider/model route therefore cannot be replayed or displayed as the
    /// route for the new request.
    pub(crate) fn invalidate_route_receipts_for_reasoning_change(&mut self) {
        self.last_effective_reasoning_effort = None;
        if self.auto_model {
            self.last_effective_model = None;
            self.last_effective_budget = None;
            self.last_effective_provider = None;
            self.last_effective_provider_identity = None;
            self.last_auto_route_receipt = None;
        }
    }

    pub fn tr(&self, id: MessageId) -> Cow<'static, str> {
        tr(self.ui_locale, id)
    }

    pub(crate) fn discover_cached_skills(
        workspace: &std::path::Path,
        skills_dir: &std::path::Path,
        config: &codewhale_runtime::config::SkillsConfig,
        plugins: &codewhale_plugins::PluginRegistry,
    ) -> Vec<(String, String)> {
        codewhale_skills::discover_for_workspace(workspace, Some(skills_dir), config, Some(plugins))
            .into_enabled()
            .list()
            .iter()
            .filter(|s| s.invocation.user_invocable())
            .map(|s| (s.name.clone(), s.user_menu_description()))
            .collect()
    }

    pub(crate) fn extension_plugin_view(
        &self,
    ) -> std::sync::Arc<codewhale_plugins::PluginRegistry> {
        codewhale_engine::extension_host::caller_view(
            &self.workspace,
            self.current_session_id.as_deref(),
            self.agent_focus
                .as_ref()
                .map(|focus| focus.agent_id.as_str()),
        )
        .unwrap_or_else(|| std::sync::Arc::clone(&self.plugin_registry))
    }

    pub fn refresh_skill_cache(&mut self) {
        codewhale_skills::clear_skill_discovery_cache();
        let skills_dir = self.skills_dir.clone();
        let cached_skills = Self::discover_cached_skills(
            &self.workspace,
            &skills_dir,
            &self.skills_config,
            self.extension_plugin_view().as_ref(),
        );
        self.install_skill_cache(cached_skills);
    }

    pub(crate) fn skill_cache_scope(&self, epoch: u64) -> SkillCacheScope {
        SkillCacheScope {
            epoch,
            workspace: self.workspace.clone(),
            skills_dir: self.skills_dir.clone(),
            config: self.skills_config.clone(),
            plugins: self.extension_plugin_view(),
        }
    }

    pub(crate) fn install_skill_cache_if_current(
        &mut self,
        scope: &SkillCacheScope,
        epoch: u64,
        cached_skills: Vec<(String, String)>,
    ) -> bool {
        if scope.epoch != epoch
            || scope.workspace != self.workspace
            || scope.skills_dir != self.skills_dir
            || !std::sync::Arc::ptr_eq(&scope.config, &self.skills_config)
            || !std::sync::Arc::ptr_eq(&scope.plugins, &self.extension_plugin_view())
        {
            return false;
        }
        self.install_skill_cache(cached_skills);
        self.needs_redraw = true;
        true
    }

    pub(crate) fn install_skill_cache(&mut self, cached_skills: Vec<(String, String)>) {
        self.hotbar_actions.replace_skills(&cached_skills);
        self.cached_skills = cached_skills;
    }

    /// Whether the onboarding provider picker should focus the saved route.
    /// A fresh home can already name a route in config. Only an unconfigured
    /// new user has the built-in default rather than a route to recover.
    pub(crate) fn onboarding_recovers_configured_route(&self) -> bool {
        self.onboarding_missing_key_recovery
            && (self.startup_route_configured || !self.onboarding_had_provider_step)
    }

    pub fn finish_onboarding_without_feature_intro(&mut self) {
        if let Err(err) = crate::tui::onboarding::mark_onboarded() {
            tracing::warn!(error = %err, "onboarding marker write failed");
            let message = self
                .tr(MessageId::OnboardingMarkFailed)
                .replace("{error}", &err.to_string());
            self.add_message(HistoryCell::Error {
                message: message.clone(),
                severity: codewhale_error_taxonomy::ErrorSeverity::Error,
                code: None,
            });
            self.push_status_toast(message, StatusToastLevel::Error, None);
            self.needs_redraw = true;
            return;
        }
        self.onboarding = OnboardingState::None;
        self.needs_redraw = true;
    }

    /// Show the one-time Fleet intro as a status line, the first time the
    /// user opens `/fleet` — never as a first-run push.
    /// It inserts no transcript message: a synthetic history cell would hide
    /// the empty launch surface before the user sends anything.
    pub fn maybe_show_feature_intro(&mut self) {
        if self.onboarding != OnboardingState::None {
            return;
        }
        // Never claim "setup is ready" when auth is still missing — e.g.
        // `--skip-onboarding` with no API key (#3985). Leave the flag unset so
        // the tip can appear after the user finishes provider setup.
        if self.onboarding_needs_api_key {
            return;
        }
        // One transaction: the "already shown?" read and the flag write must not
        // straddle another writer's whole-file save.
        let write = Settings::transact_opt(|settings| {
            if settings.feature_intro_shown {
                return Ok(None);
            }
            settings.feature_intro_shown = true;
            Ok(Some(()))
        });
        match write {
            Ok(None) => return,
            Ok(Some(())) => {}
            Err(err) => {
                tracing::warn!(error = %err, "feature intro flag write failed");
                let message = self
                    .tr(MessageId::FeatureIntroFlagSaveFailed)
                    .replace("{error}", &err.to_string());
                self.show_command_result(message, StatusToastLevel::Error);
                return;
            }
        }
        self.show_command_result(
            self.tr(MessageId::FleetReadyNotice).into_owned(),
            StatusToastLevel::Success,
        );
        self.needs_redraw = true;
    }

    /// Apply a locale tag selected from the onboarding language picker (#566).
    /// Persists the value to settings.toml and immediately
    /// re-resolves `ui_locale` so the rest of onboarding renders in the new
    /// language. `App` doesn't keep `Settings` resident — it loads on entry
    /// and rewrites on exit, mirroring the pattern used by the `/config`
    /// surface.
    pub fn set_locale_from_onboarding(&mut self, tag: &str) -> anyhow::Result<()> {
        let locale = Settings::transact(|settings| {
            settings.set("locale", tag)?;
            Ok(settings.locale.clone())
        })?;
        self.ui_locale = codewhale_localization::resolve_locale(&locale);
        self.needs_redraw = true;
        Ok(())
    }

    /// Locale tag currently persisted in settings.toml (or
    /// `"auto"` when no settings file exists). Used by the onboarding
    /// language picker to highlight the current selection without `App`
    /// having to keep `Settings` resident.
    pub fn current_locale_tag(&self) -> String {
        Settings::load()
            .map(|s| s.locale)
            .unwrap_or_else(|_| "auto".to_string())
    }

    pub fn set_mode(&mut self, mode: AppMode) -> bool {
        let previous_mode = self.mode;
        if previous_mode == mode && !self.yolo {
            return false;
        }
        let permission_before = self.permission_receipt_label();

        self.mode = mode;
        // Mode chip lives in the header — skip redundant status/toast copy.

        // Mode cycling is untangled from permission policy (#3386). The user
        // only edits the durable permission surface while in Agent mode, so
        // refresh the baseline from the live mirrors whenever we leave Agent —
        // before any transient Plan/YOLO policy overwrites them. This subsumes
        // the old per-mode `YoloRestoreState`/`PlanRestoreState` snapshots:
        // cross-mode hops (Plan -> YOLO, YOLO -> Plan) do not touch the baseline,
        // so YOLO's elevated authority never bleeds into the restored Agent
        // surface (#3279).
        if previous_mode.uses_agent_baseline() && !self.yolo {
            self.mode_prefs = ModeSessionPrefs {
                agent_allow_shell: self.allow_shell,
                agent_trust_mode: self.trust_mode,
                agent_approval_mode: self.approval_mode,
            };
        }

        let policy = base_policy_for_mode(mode, &self.mode_prefs);
        self.allow_shell = policy.allow_shell;
        self.trust_mode = policy.trust_mode;
        self.approval_mode = policy.approval_mode;
        self.yolo = matches!(policy.approval_mode, ApprovalMode::Bypass);

        self.finish_mode_change(previous_mode, &permission_before);
        true
    }

    /// Shared tail of every mode transition: ModeChange hooks plus redraw.
    /// Built from `base_hook_context` so this event carries the same session
    /// id, workspace, model, and token total as every other event — it used
    /// to omit `DEEPSEEK_SESSION_ID` entirely, which made mode transitions
    /// uncorrelatable with the session they belonged to.
    fn finish_mode_change(&mut self, previous_mode: AppMode, permission_before: &str) {
        let context = self
            .base_hook_context()
            .with_mode(self.mode.hook_label())
            .with_previous_mode(previous_mode.hook_label());
        if let Err(error) = self.submit_hooks(HookEvent::ModeChange, context) {
            self.surface_observer_hook_submission_failure(error);
        }
        self.record_permission_change(permission_before);
        self.needs_redraw = true;
    }

    /// Apply a *user-facing* mode selection: change the live session mode and
    /// persist it as the startup default.
    ///
    /// This is the difference between [`Self::set_mode`] and this method.
    /// `set_mode` is the session-only primitive — session restore and preset
    /// application use it because they are re-installing a mode the user
    /// already chose elsewhere, and re-persisting there would let a restored
    /// session silently rewrite the startup default. Every interactive
    /// selector (the Shift+Tab permission dial, the Alt+A/P shortcuts, the
    /// hotbar mode actions) goes through here instead, so "I switched to Plan"
    /// survives a restart (reported by Hunter against v0.9.1).
    ///
    /// The write is queued, not performed here: it is ordered behind every
    /// earlier selection by [`StartupDefaultsWriter`], and a failure surfaces
    /// through [`Self::drain_startup_default_failures`] rather than being
    /// dropped.
    ///
    /// What is persisted is `self.mode` — the mode `set_mode` actually
    /// installed — not the requested enum.
    ///
    /// The outcome is typed, not a bool, so callers can tell a live change
    /// from a selection that only saved the startup default:
    ///
    /// - [`SettingSelection::Changed`] — live mode moved *and* the startup
    ///   default was queued.
    /// - [`SettingSelection::PersistedSame`] — live mode was already the
    ///   requested one, but the startup default was still queued. This is a
    ///   real, reportable action: after a session restore the live mode and the
    ///   startup default routinely disagree.
    ///
    /// Mode is not turn-locked: a change during a running turn is sent to the
    /// engine, which applies it at its next step boundary in that turn.
    ///
    /// [`StartupDefaultsWriter`]: crate::tui::startup_defaults::StartupDefaultsWriter
    pub fn select_mode(&mut self, mode: AppMode) -> SettingSelection {
        let changed = self.set_mode(mode);
        // Persist an explicit selection even when it matches the live mode.
        // A restored session can be Plan while the startup default remains
        // Work; choosing Plan again is a request to make the visible state
        // durable, not a no-op.
        self.startup_defaults
            .spawn(crate::tui::startup_defaults::StartupDefaults::mode(
                self.mode,
            ));
        if changed {
            SettingSelection::Changed
        } else {
            SettingSelection::PersistedSame
        }
    }

    /// The receipt for an accepted selection that did not move live state.
    ///
    /// Without it a same-live selection is indistinguishable from a refusal on
    /// screen, even though it wrote the file the user was trying to change.
    #[must_use]
    pub fn mode_startup_default_receipt(&self, mode: AppMode) -> String {
        self.tr(MessageId::ModeAlreadyActiveSavedAsDefault)
            .replace("{mode}", &mode.display_name_localized(self.ui_locale))
    }

    /// Surface any startup-default write that failed since the last drain.
    /// Called once per event-loop iteration.
    pub fn drain_startup_default_failures(&mut self) {
        for failure in self.startup_defaults.drain_failures() {
            let message = self.startup_default_failure_message(&failure);
            self.push_status_toast(message, StatusToastLevel::Warning, Some(8_000));
        }
    }

    /// Translate a typed startup-default failure at the locale boundary.
    ///
    /// The writer runs on a blocking pool and knows nothing about the user's
    /// locale, so it reports `StartupDefaultSubject` values and a path-free
    /// detail. Turning those into a sentence is this side's job.
    #[must_use]
    pub fn startup_default_failure_message(
        &self,
        failure: &crate::tui::startup_defaults::StartupDefaultFailure,
    ) -> String {
        use crate::tui::startup_defaults::StartupDefaultSubject;

        let subject = if failure.subjects.is_empty() {
            self.tr(MessageId::StartupDefaultSubjectAll).into_owned()
        } else {
            failure
                .subjects
                .iter()
                .map(|subject| {
                    self.tr(match subject {
                        StartupDefaultSubject::Mode => MessageId::StartupDefaultSubjectMode,
                        StartupDefaultSubject::Thinking => MessageId::StartupDefaultSubjectThinking,
                        StartupDefaultSubject::PetMode => MessageId::ConfigLabelPetMode,
                        StartupDefaultSubject::WhaleName => MessageId::ConfigLabelWhaleName,
                        StartupDefaultSubject::WhaleColor => MessageId::ConfigLabelWhaleColor,
                    })
                    .into_owned()
                })
                .collect::<Vec<_>>()
                // A separator, not a word: composed in code per the crate's
                // localization rules.
                .join(" + ")
        };
        self.tr(MessageId::StartupDefaultNotSaved)
            .replace("{setting}", &subject)
            .replace("{error}", &failure.detail)
    }

    fn notify_yolo_compat_once(&mut self) {
        if self.yolo_compat_notified {
            return;
        }
        self.yolo_compat_notified = true;
        // Per-install suppression: check the persisted flag so the toast
        // appears exactly once across sessions, not every launch.
        if let Ok(settings) = codewhale_runtime::settings::Settings::load()
            && settings.yolo_deprecation_shown
        {
            return;
        }
        // Persist the flag best-effort; toast still fires even if the write
        // fails (retries on the next attempt).
        let _ = codewhale_runtime::settings::Settings::transact(|settings| {
            settings.yolo_deprecation_shown = true;
            Ok(())
        });
        self.push_status_toast(
            "Legacy full-access mode is deprecated — use Work + Full Access (Shift+Tab)"
                .to_string(),
            StatusToastLevel::Warning,
            Some(8_000),
        );
    }

    fn notify_operate_retired_once(&mut self) {
        if self.operate_retired_notified {
            return;
        }
        self.operate_retired_notified = true;
        if let Ok(settings) = codewhale_runtime::settings::Settings::load()
            && settings.operate_deprecation_shown
        {
            return;
        }
        let _ = codewhale_runtime::settings::Settings::transact(|settings| {
            settings.operate_deprecation_shown = true;
            Ok(())
        });
        self.push_status_toast(
            "Operate mode was retired — this session starts in Work; /fleet runs parallel agents"
                .to_string(),
            StatusToastLevel::Info,
            Some(10_000),
        );
    }

    pub(crate) fn notify_account_preferences_not_loaded(&mut self) {
        let sign_in = account_sign_in_marker(self.config_profile.as_deref());
        self.notify_account_preferences_not_loaded_for(&sign_in);
    }

    fn notify_account_preferences_not_loaded_for(&mut self, sign_in: &str) {
        let first_for_sign_in = Settings::transact_opt(|settings| {
            if settings.account_preferences_notice_shown.as_deref() == Some(sign_in) {
                return Ok(None);
            }
            settings.account_preferences_notice_shown = Some(sign_in.to_string());
            Ok(Some(()))
        });
        if matches!(first_for_sign_in, Ok(None)) {
            return;
        }
        let text = self
            .tr(MessageId::AccountPreferencesNotLoaded)
            .replace("{command}", "codewhale login");
        self.push_status_toast_record(StatusToast::standing(
            text,
            StatusToastLevel::Warning,
            ACCOUNT_PREFERENCES_NOTICE,
        ));
    }

    pub(crate) fn dismiss_account_preferences_notice(&mut self) -> bool {
        let before = self.status_toasts.len();
        self.retire_event_notices(ACCOUNT_PREFERENCES_NOTICE);
        self.status_toasts.len() != before
    }

    pub(crate) fn refresh_agent_approved_plugins_notice(&mut self) {
        self.retire_event_notices(AGENT_APPROVED_PLUGINS_NOTICE);
        let names = active_agent_approved_plugin_names(&self.plugin_registry);
        if names.is_empty() {
            return;
        }
        let text = self
            .tr(MessageId::CmdPluginAuditSessionNotice)
            .replace("{names}", &names.join(", "));
        self.push_status_toast_record(StatusToast::standing(
            text,
            StatusToastLevel::Warning,
            AGENT_APPROVED_PLUGINS_NOTICE,
        ));
    }

    /// One-release migration notice for the Shift+Tab/Ctrl+T rebinding: users
    /// pressing Shift+Tab expecting the old thinking cycle land here first.
    fn notify_keybinding_migration_once(&mut self) {
        if self.keybinding_migration_notified {
            return;
        }
        self.keybinding_migration_notified = true;
        self.push_status_toast(
            "Shift+Tab now cycles permissions — reasoning effort moved to Ctrl+T".to_string(),
            StatusToastLevel::Info,
            Some(8_000),
        );
    }

    /// Whether a route setting is locked because a turn is in flight.
    ///
    /// While `is_loading`, the model, provider and thinking the engine is
    /// acting on must not shift underneath it, so those changes are refused
    /// (#2982). Mode and permissions are not locked: the engine applies them
    /// at its next step boundary in the same turn. Returns true (and posts a concise status message) if
    /// the change should be rejected — the caller leaves the selection unchanged
    /// so the chip "twitches" back instead of moving.
    ///
    /// `subject` is a `MessageId`, not a `&str`, so the refusal is translated
    /// as one sentence in the user's locale instead of splicing an English noun
    /// into a translated template.
    pub(crate) fn reject_setting_change_while_busy(&mut self, subject: MessageId) -> bool {
        if self.is_loading {
            let message = self.setting_locked_message(subject);
            self.show_command_result(message, StatusToastLevel::Warning);
            self.needs_redraw = true;
            true
        } else {
            false
        }
    }

    /// The localized "locked while a turn is running" sentence for `subject`.
    #[must_use]
    pub(crate) fn setting_locked_message(&self, subject: MessageId) -> String {
        self.tr(MessageId::SettingLockedDuringTurn)
            .replace("{setting}", self.tr(subject).as_ref())
    }

    /// Show the startup-default receipt for a selection that did not move live
    /// mode. `Changed` and `Refused` already have their own messaging (the mode
    /// chip, and `reject_setting_change_while_busy` respectively).
    pub(crate) fn report_mode_selection(&mut self, mode: AppMode, outcome: SettingSelection) {
        if outcome == SettingSelection::PersistedSame {
            let receipt = self.mode_startup_default_receipt(mode);
            self.show_command_result(receipt, StatusToastLevel::Success);
            self.needs_redraw = true;
        }
    }

    /// Cycle reasoning-effort through the active route's distinct tiers.
    ///
    /// Typed for the same reason as [`Self::select_mode`]: a bool could not tell
    /// the hotbar whether the turn lock refused the action or the provider
    /// simply exposes a single tier.
    pub fn cycle_effort(&mut self) -> SettingSelection {
        self.cycle_effort_checked()
            .unwrap_or(SettingSelection::Refused)
    }

    pub(crate) fn cycle_effort_checked(&mut self) -> Result<SettingSelection, String> {
        if self.reject_setting_change_while_busy(MessageId::SettingSubjectThinking) {
            return Ok(SettingSelection::Refused);
        }
        let previous = self.reasoning_effort;
        self.apply_reasoning_effort_cycle()?;
        if self.reasoning_effort == previous {
            Ok(SettingSelection::PersistedSame)
        } else {
            Ok(SettingSelection::Changed)
        }
    }

    /// Advance reasoning effort to the next tier for the active route and
    /// surface the change: set a status message and refresh the compaction
    /// budget. Auto routing and concrete models alike walk the same ladder as
    /// `/model` and `/effort`. Shared by the Ctrl+T shortcut (`cycle_effort`) and the
    /// hotbar `reasoning.cycle` action so the two paths cannot drift.
    pub(crate) fn apply_reasoning_effort_cycle(&mut self) -> Result<(), String> {
        let requested = self.next_reasoning_effort_for_active_route();
        self.commit_reasoning_effort_checked(requested)
    }

    fn next_reasoning_effort_for_active_route(&self) -> ReasoningEffort {
        let (provider, base_url, model) = match self.active_reasoning_route_truth() {
            Some((provider, _, endpoint, model)) => (provider, endpoint, model),
            None => (
                self.api_provider,
                self.active_route_base_url.as_str(),
                self.model.as_str(),
            ),
        };
        // The exact ladder the `/model` picker shows for this route, Auto
        // routing included (#6650). On a concrete route every rung is a
        // distinct effective tier; under Auto routing the tier is decided at
        // dispatch, so neighbouring preferences may still resolve to one tier.
        let efforts = crate::tui::model_picker::picker_efforts_for_route(
            provider,
            base_url,
            model,
            self.auto_model,
        );
        // A persisted value the ladder dropped as an alias (DeepSeek `medium`)
        // enters at the rung it already resolves to, so the first press moves
        // past it instead of re-selecting the same effective tier.
        let current = self.reasoning_effort;
        let anchor = if self.auto_model || efforts.contains(&current) {
            current
        } else {
            let tier = crate::tui::model_picker::effective_tier_for_route(
                current, provider, base_url, model,
            );
            if efforts.contains(&tier) {
                tier
            } else {
                current
            }
        };
        anchor.cycle_next_in(&efforts)
    }

    pub(crate) fn commit_reasoning_effort(&mut self, requested: ReasoningEffort) {
        let _ = self.commit_reasoning_effort_checked(requested);
    }

    pub(crate) fn commit_reasoning_effort_checked(
        &mut self,
        requested: ReasoningEffort,
    ) -> Result<(), String> {
        let effective = self.effective_reasoning_effort_for_active_route(requested);
        let route_truth = self.active_reasoning_route_truth();
        let provider_kind = route_truth.map_or(self.api_provider, |(provider, _, _, _)| provider);
        let provider = route_truth.map_or_else(
            || self.provider_identity_for_persistence().to_string(),
            |(_, provider_identity, _, _)| provider_identity.to_string(),
        );
        let endpoint_identity = route_truth.map(|(_, _, endpoint, _)| {
            codewhale_engine::route_receipt::endpoint_identity(endpoint)
        });
        let model = route_truth.map(|(_, _, _, model)| model.to_string());
        if let Some(work) = self.runtime_services.work.clone()
            && let Err(err) = work.record_reasoning_effort_change(
                self.current_session_id.as_deref(),
                requested.into(),
                effective.into(),
                provider_kind,
                &provider,
                endpoint_identity.as_deref(),
                model.as_deref(),
            )
        {
            let msg = format!("Reasoning effort unchanged: Work receipt failed ({err})");
            self.show_command_result(msg.clone(), StatusToastLevel::Error);
            self.needs_redraw = true;
            return Err(msg);
        }
        self.reasoning_effort = requested;
        self.session_setting_overrides.remove("reasoning_effort");
        self.fleet_reasoning_applied = false;
        self.reasoning_effort_preference = Some(requested);
        self.invalidate_route_receipts_for_reasoning_change();
        // Same persistence owner as the model/effort pickers, so Ctrl+T and the
        // hotbar `reasoning.cycle` action restore on restart exactly like a
        // picker selection does. Only the *requested* tier is persisted — the
        // effective tier is a per-turn route fact, not a user preference.
        self.startup_defaults.spawn(
            crate::tui::startup_defaults::StartupDefaults::reasoning_effort(requested.as_setting()),
        );
        self.update_model_compaction_budget();
        self.show_command_result(
            format!(
                "Reasoning effort: {}",
                Self::reasoning_effort_resolution_label(requested, effective, self.api_provider)
            ),
            StatusToastLevel::Info,
        );
        self.needs_redraw = true;
        Ok(())
    }

    #[must_use]
    pub fn permission_dial_next(&self) -> (AppMode, ApprovalMode) {
        if self.mode == AppMode::Plan {
            return (
                AppMode::Agent,
                if self.auto_review_disabled {
                    ApprovalMode::Bypass
                } else {
                    ApprovalMode::Auto
                },
            );
        }
        match self.approval_mode {
            ApprovalMode::AcceptEdits => (AppMode::Plan, ApprovalMode::AcceptEdits),
            current => (
                AppMode::Agent,
                current.cycle_permission_next_with_auto_review(self.auto_review_disabled),
            ),
        }
    }

    pub fn step_permission_dial(&mut self, root_control: bool) -> DialStep {
        let (mode, posture) = self.permission_dial_next();
        let current_posture = if self.mode == AppMode::Plan {
            self.mode_prefs.agent_approval_mode
        } else {
            self.approval_mode
        };
        let was_auto = self.mode_prefs.agent_approval_mode == ApprovalMode::Auto
            || self.approval_mode == ApprovalMode::Auto;
        let permission_before = self.permission_receipt_label();
        self.permission_receipt_deferred = true;
        let mut step = DialStep::default();
        if mode != self.mode {
            step.mode_changed = self.select_mode(mode) == SettingSelection::Changed;
        }
        if posture != current_posture {
            step.posture_changed = if root_control {
                self.select_root_approval_posture(posture)
            } else {
                self.select_approval_posture(posture)
            };
            let posture_locked = if root_control {
                !self.approval_policy_root_editable
            } else {
                self.approval_policy_locked()
            };
            if !step.posture_changed && !step.mode_changed && posture_locked {
                step.mode_changed = self.select_mode(AppMode::Plan) == SettingSelection::Changed;
            }
        }
        self.permission_receipt_deferred = false;
        self.record_permission_change(&permission_before);
        if !was_auto
            && (self.approval_mode == ApprovalMode::Auto
                || self.mode_prefs.agent_approval_mode == ApprovalMode::Auto)
            && self.has_suspended_broad_allows()
        {
            self.emit_auto_review_broad_allows_paused_note();
        }
        step
    }

    /// Set the durable Agent permission posture.
    pub fn select_approval_posture(&mut self, next: ApprovalMode) -> bool {
        if next == ApprovalMode::Auto && self.auto_review_disabled {
            self.push_status_toast(
                "Auto-Review is disabled by managed configuration (`auto_review.disabled = true`)"
                    .to_string(),
                StatusToastLevel::Warning,
                Some(6_000),
            );
            self.needs_redraw = true;
            return false;
        }
        if self.approval_policy_locked() {
            self.push_status_toast(
                "Permissions are controlled by config or managed requirements".to_string(),
                StatusToastLevel::Warning,
                Some(6_000),
            );
            self.needs_redraw = true;
            return false;
        }
        if let Err(err) = Self::persist_permission_posture(next) {
            self.push_status_toast(
                format!("Permissions were not changed: could not save TUI posture ({err})"),
                StatusToastLevel::Warning,
                Some(8_000),
            );
            self.needs_redraw = true;
            return false;
        }
        self.finish_approval_posture_change(next);
        true
    }

    /// Set permissions when the only controlling source is the user's
    /// editable root `config.toml` key. Shift+Tab is an explicit request to
    /// adopt the TUI posture, so persist the next setting first, then remove
    /// the shadowing root key. Roll back the setting if that removal fails.
    pub fn select_root_approval_posture(&mut self, next: ApprovalMode) -> bool {
        if next == ApprovalMode::Auto && self.auto_review_disabled {
            self.push_status_toast(
                "Auto-Review is disabled by managed configuration (`auto_review.disabled = true`)"
                    .to_string(),
                StatusToastLevel::Warning,
                Some(6_000),
            );
            self.needs_redraw = true;
            return false;
        }
        if !self.approval_policy_root_editable {
            self.push_status_toast(
                "Permissions are controlled by a non-editable policy source".to_string(),
                StatusToastLevel::Warning,
                Some(6_000),
            );
            self.needs_redraw = true;
            return false;
        }

        if let Err(reason) = self.adopt_root_approval_posture(next) {
            self.push_status_toast(
                format!("Permissions were not changed: {reason}"),
                StatusToastLevel::Warning,
                Some(8_000),
            );
            self.needs_redraw = true;
            return false;
        }

        true
    }

    /// Save a real TUI permission posture and release the user-owned root
    /// `approval_policy` that would otherwise shadow it. This is shared by
    /// Shift+Tab and the config choice editor so both surfaces make the same
    /// atomic transition from raw policy tokens to the three product postures.
    pub(crate) fn adopt_root_approval_posture(&mut self, next: ApprovalMode) -> Result<(), String> {
        if !self.approval_policy_root_editable {
            return Err("the root approval policy is not editable".to_string());
        }

        let active_config_path =
            codewhale_runtime::config::resolve_load_config_path(self.config_path.clone())
                .map_err(|error| error.to_string())?;
        // The posture commit, the root-key release, and the rollback are one
        // critical section. Two `Settings::transact` calls would expose the
        // uncommitted middle state — a concurrent writer (a queued startup-default
        // drain, say) could load the new posture, and the rollback save would then
        // also revert whatever that writer had committed in between.
        /// Why the critical section ended, carried out so every toast is
        /// pushed after the settings lock is released.
        enum RootPostureOutcome {
            Committed,
            Failed(String),
        }

        let posture = Self::approval_posture_setting(next).to_string();
        let outcome = codewhale_runtime::settings::with_settings_transaction(|transaction| {
            let mut settings = match transaction.load() {
                Ok(settings) => settings,
                Err(err) => {
                    return Ok(RootPostureOutcome::Failed(format!(
                        "could not load TUI settings ({err})"
                    )));
                }
            };
            let previous = settings.permission_posture.clone();
            settings.permission_posture = Some(posture);
            if let Err(err) = transaction.save(&settings) {
                return Ok(RootPostureOutcome::Failed(format!(
                    "could not save TUI posture ({err})"
                )));
            }

            if let Err(err) = codewhale_runtime::config_persistence::persist_unset_root_key(
                active_config_path.as_deref(),
                "approval_policy",
            ) {
                settings.permission_posture = previous;
                let rollback_note = transaction
                    .save(&settings)
                    .err()
                    .map(|rollback| format!("; settings rollback also failed: {rollback}"))
                    .unwrap_or_default();
                return Ok(RootPostureOutcome::Failed(format!(
                    "could not release root config policy ({err}){rollback_note}"
                )));
            }
            Ok(RootPostureOutcome::Committed)
        })
        .unwrap_or_else(|err| {
            RootPostureOutcome::Failed(format!("could not lock TUI settings ({err})"))
        });
        if let RootPostureOutcome::Failed(reason) = outcome {
            return Err(reason);
        }

        self.clear_saved_approval_policy_lock();
        self.finish_approval_posture_change(next);
        Ok(())
    }

    fn approval_posture_setting(mode: ApprovalMode) -> &'static str {
        match mode {
            ApprovalMode::Suggest => "ask",
            ApprovalMode::AcceptEdits => "accept-edits",
            ApprovalMode::Auto => "auto-review",
            ApprovalMode::Bypass => "full-access",
            ApprovalMode::Never => "never",
        }
    }

    /// Persist the Shift+Tab permission posture.
    ///
    /// Synchronous on purpose: `select_approval_posture` only moves the live
    /// posture if this succeeded, so the keystroke already required the write.
    /// It runs inside [`Settings::transact`] so it cannot interleave with a
    /// queued mode/thinking write — the two used to load the same bytes and the
    /// later save reverted the other's field.
    fn persist_permission_posture(next: ApprovalMode) -> anyhow::Result<()> {
        Settings::transact(|settings| {
            settings.permission_posture = Some(Self::approval_posture_setting(next).to_string());
            Ok(())
        })
    }

    fn finish_approval_posture_change(&mut self, next: ApprovalMode) {
        let was_auto = self.mode_prefs.agent_approval_mode == ApprovalMode::Auto;
        self.set_agent_approval_posture(next);
        self.needs_redraw = true;
        // In Plan the new posture is real but dormant, and the footer chip
        // alone would imply it is live. Say when it starts applying instead of
        // refusing the change.
        if self.mode == AppMode::Plan {
            self.push_status_toast(
                format!(
                    "Permissions set to {}. Plan stays Read Only; this applies in Work.",
                    next.permission_chip_label()
                ),
                StatusToastLevel::Info,
                Some(5_000),
            );
        }
        if !self.permission_receipt_deferred
            && !was_auto
            && next == ApprovalMode::Auto
            && self.has_suspended_broad_allows()
        {
            self.emit_auto_review_broad_allows_paused_note();
        }
        // Footer permission chip is canonical — no status toast for the new
        // value, only the one-shot rebinding notice.
        self.notify_keybinding_migration_once();
    }

    /// Replace the complete durable Act baseline and project it onto the live
    /// runtime when the current mode uses that baseline. Keeping these three
    /// fields together prevents setup presets from updating a live mirror while
    /// leaving the next Plan → Act transition stale.
    pub fn set_agent_runtime_baseline(
        &mut self,
        allow_shell: bool,
        trust_mode: bool,
        approval_mode: ApprovalMode,
    ) {
        self.mode_prefs = ModeSessionPrefs {
            agent_allow_shell: allow_shell,
            agent_trust_mode: trust_mode,
            agent_approval_mode: approval_mode,
        };
        if self.mode.uses_agent_baseline() {
            let policy = base_policy_for_mode(self.mode, &self.mode_prefs);
            self.allow_shell = policy.allow_shell;
            self.trust_mode = policy.trust_mode;
            self.approval_mode = policy.approval_mode;
            self.yolo = matches!(policy.approval_mode, ApprovalMode::Bypass);
        }
    }

    #[must_use]
    pub(crate) fn agent_trust_baseline(&self) -> bool {
        self.mode_prefs.agent_trust_mode
    }

    /// Update the durable Act shell choice without disturbing trust or
    /// approval. The live mirror changes only while Act owns the runtime.
    pub fn set_agent_shell_access(&mut self, allow_shell: bool) {
        self.set_agent_runtime_baseline(
            allow_shell,
            self.mode_prefs.agent_trust_mode,
            self.mode_prefs.agent_approval_mode,
        );
    }

    #[must_use]
    pub fn has_suspended_broad_allows(&self) -> bool {
        !self
            .exec_policy_engine
            .suspended_broad_allow_descriptions()
            .is_empty()
            || !self.auto_review_broad_allow_warnings.is_empty()
    }

    fn emit_auto_review_broad_allows_paused_note(&mut self) {
        let content = self
            .tr(MessageId::AutoReceiptBroadAllowsPaused)
            .into_owned();
        self.add_message(HistoryCell::System { content });
        self.needs_redraw = true;
    }

    /// Host path for `/auto`: persist Auto-Review as the TUI permission
    /// posture without inventing a second runtime.
    pub fn apply_auto_review_posture(&mut self) -> Result<(), String> {
        self.apply_agent_posture_with_note(ApprovalMode::Auto, false)
    }

    pub fn apply_cli_permission_mode(
        &mut self,
        permission_mode: Option<codewhale_engine::runtime_options::PermissionMode>,
    ) {
        let Some(permission_mode) = permission_mode else {
            return;
        };
        match permission_mode {
            codewhale_engine::runtime_options::PermissionMode::Plan => {
                self.set_mode(AppMode::Plan);
            }
            other => {
                if let Some(approval) = other.approval_mode() {
                    if approval == ApprovalMode::Auto && self.auto_review_disabled {
                        return;
                    }
                    if !self.approval_policy_requirements_managed
                        && (!self.approval_policy_locked() || self.approval_policy_root_editable)
                    {
                        let was_auto = self.approval_mode == ApprovalMode::Auto;
                        self.mode = AppMode::Agent;
                        self.set_agent_approval_posture(approval);
                        if !was_auto
                            && self.approval_mode == ApprovalMode::Auto
                            && self.has_suspended_broad_allows()
                        {
                            self.emit_auto_review_broad_allows_paused_note();
                        }
                    }
                }
            }
        }
    }

    /// Persist `next` as the TUI permission posture. Same write as Shift+Tab
    /// landing on it; Plan stays read-only and only the Act baseline moves.
    /// Shared by `/auto` and the Plan hand-off.
    pub fn apply_agent_posture(&mut self, next: ApprovalMode) -> Result<(), String> {
        self.apply_agent_posture_with_note(next, true)
    }

    fn apply_agent_posture_with_note(
        &mut self,
        next: ApprovalMode,
        emit_broad_allow_note: bool,
    ) -> Result<(), String> {
        if next == ApprovalMode::Auto && self.auto_review_disabled {
            return Err(
                "Auto-Review is disabled by managed configuration (`auto_review.disabled = true`)"
                    .to_string(),
            );
        }
        if self.approval_policy_locked() {
            return Err("Permissions are controlled by config or managed requirements".to_string());
        }
        let was_auto = self.agent_approval_baseline() == ApprovalMode::Auto;
        Self::persist_permission_posture(next)
            .map_err(|err| format!("could not save TUI posture ({err})"))?;
        self.set_agent_approval_posture(next);
        if emit_broad_allow_note
            && !was_auto
            && next == ApprovalMode::Auto
            && self.has_suspended_broad_allows()
        {
            self.emit_auto_review_broad_allows_paused_note();
        }
        self.needs_redraw = true;
        Ok(())
    }

    /// The durable Act permission posture, whichever mode is live.
    #[must_use]
    pub(crate) fn agent_approval_baseline(&self) -> ApprovalMode {
        self.mode_prefs.agent_approval_mode
    }

    /// Update the durable Act approval choice. Entering Full Access enables
    /// trust mode; leaving it removes that implicit elevation while preserving
    /// an independently enabled trust baseline in other posture transitions.
    /// Plan remains read-only.
    pub fn set_agent_approval_posture(&mut self, next: ApprovalMode) {
        let permission_before = self.permission_receipt_label();
        let trust_mode = if next == ApprovalMode::Bypass {
            true
        } else if self.mode_prefs.agent_approval_mode == ApprovalMode::Bypass {
            false
        } else {
            self.mode_prefs.agent_trust_mode
        };
        self.set_agent_runtime_baseline(self.mode_prefs.agent_allow_shell, trust_mode, next);
        self.record_permission_change(&permission_before);
    }

    pub fn sync_auto_review_paused_posture(&mut self, next: ApprovalMode) {
        let trust_mode = if next == ApprovalMode::Bypass {
            true
        } else if self.mode_prefs.agent_approval_mode == ApprovalMode::Bypass {
            false
        } else {
            self.mode_prefs.agent_trust_mode
        };
        self.revoke_approvable_auto_review_receipts();
        self.set_agent_runtime_baseline(self.mode_prefs.agent_allow_shell, trust_mode, next);
        if !self.approval_policy_locked()
            && let Err(err) = Self::persist_permission_posture(next)
        {
            tracing::warn!(%err, "failed to persist auto-review paused permission posture");
            let warning = format!(
                "Auto-Review paused for this session only: could not save TUI posture ({err}); previous posture will reload on restart"
            );
            self.add_message(HistoryCell::System {
                content: warning.clone(),
            });
            self.push_status_toast(warning, StatusToastLevel::Warning, Some(10_000));
        }
        self.needs_redraw = true;
    }

    pub fn revoke_approvable_auto_review_receipts(&mut self) {
        for entry in &mut self.auto_review_blocked_receipts {
            if !entry.approved {
                entry.approvable = false;
            }
        }
    }

    #[allow(clippy::too_many_arguments)]
    pub fn record_auto_review_blocked_receipt(
        &mut self,
        receipt_id: Option<String>,
        tool_id: String,
        tool_name: String,
        gate: String,
        verdict: String,
        rule: Option<String>,
        reason: String,
        call_digest: Option<String>,
        action_summary: String,
    ) {
        self.record_auto_review_blocked_receipt_for_agent(
            None,
            receipt_id,
            tool_id,
            tool_name,
            gate,
            verdict,
            rule,
            reason,
            call_digest,
            action_summary,
        );
    }

    #[allow(clippy::too_many_arguments)]
    pub fn record_auto_review_blocked_receipt_for_agent(
        &mut self,
        agent_id: Option<String>,
        receipt_id: Option<String>,
        tool_id: String,
        tool_name: String,
        gate: String,
        verdict: String,
        rule: Option<String>,
        reason: String,
        call_digest: Option<String>,
        action_summary: String,
    ) {
        let approvable = agent_id.is_none()
            && receipt_id.as_deref().is_some_and(|id| !id.is_empty())
            && call_digest
                .as_deref()
                .is_some_and(|digest| !digest.is_empty());
        if let Some(ref id) = receipt_id
            && !id.is_empty()
            && self
                .auto_review_blocked_receipts
                .iter()
                .any(|entry| entry.receipt_id == *id)
        {
            return;
        }
        if self.auto_review_blocked_receipts.len() >= 100 {
            self.auto_review_blocked_receipts.remove(0);
        }
        self.auto_review_blocked_receipts.push(
            codewhale_engine::core::authority::auto_review::AutoReviewBlockedAction {
                receipt_id: receipt_id.unwrap_or_default(),
                call_digest: call_digest.unwrap_or_default(),
                tool_id,
                tool_name,
                action_summary,
                rule,
                reason,
                gate,
                verdict,
                approved: false,
                approvable,
                agent_id,
            },
        );
    }

    pub fn mark_auto_review_receipt_approved(&mut self, target: &str) {
        if target.is_empty() {
            return;
        }
        for entry in &mut self.auto_review_blocked_receipts {
            if entry.receipt_id == target || entry.call_digest == target {
                entry.approved = true;
            }
        }
    }

    #[must_use]
    pub(crate) fn effective_permission_label(&self) -> String {
        crate::tui::underwater::permission_label(self).into_owned()
    }

    fn permission_receipt_label(&self) -> String {
        crate::tui::underwater::dial_chip_for(self.ui_locale, self.mode, self.approval_mode)
            .0
            .into_owned()
    }

    fn record_permission_change(&mut self, before: &str) {
        if self.permission_receipt_deferred {
            return;
        }
        let after = self.permission_receipt_label();
        if after == before {
            return;
        }
        let content = self
            .tr(MessageId::PermissionsChangedReceipt)
            .replace("{label}", &after);
        self.add_message(HistoryCell::System { content });
        self.needs_redraw = true;
    }

    #[must_use]
    pub fn approval_policy_locked(&self) -> bool {
        self.approval_policy_locked
    }

    #[cfg(test)]
    #[must_use]
    pub fn approval_policy_requirements_managed(&self) -> bool {
        self.approval_policy_requirements_managed
    }

    /// Session transitions must never detach live runtime producers. Late
    /// engine, compaction, purge, or background-task events could otherwise
    /// contaminate the replacement session after clear/load/new.
    #[must_use]
    pub fn session_transition_blocked(&self) -> bool {
        !self.session_transition_blockers().is_empty()
    }

    /// Why a session transition is blocked, in operator terms. Empty means the
    /// transition is allowed; [`Self::session_transition_blocked`] derives from
    /// this same list so the gate and its explanation cannot drift.
    ///
    /// A dispatch still resolving its route, and a locally cancelled turn
    /// whose terminal event has not landed, both belong to this session:
    /// switching now would hand the next session a stale suppression that
    /// cancels its first turn, or a dispatch bound to the old one (U02-10).
    #[must_use]
    pub fn session_transition_blockers(&self) -> Vec<String> {
        let mut blockers = Vec::new();
        if self.pending_fresh_session.is_some() {
            blockers.push("a new session is awaiting Engine confirmation".to_string());
        }

        let mut tasks: Vec<&TaskPanelEntry> = self
            .task_panel
            .iter()
            .filter(|task| matches!(task.status.as_str(), "queued" | "running"))
            .collect();
        let hidden = tasks.len().saturating_sub(MAX_TRANSITION_BLOCKER_TASKS);
        tasks.truncate(MAX_TRANSITION_BLOCKER_TASKS);
        blockers.extend(Self::transition_blocker_task_lines(&tasks));
        if hidden > 0 {
            blockers.push(format!("…and {hidden} more"));
        }

        if self.is_loading {
            blockers.push("the session is still busy with the current turn".to_string());
        }
        if self.dispatch_in_flight {
            blockers.push("an earlier message is still resolving its route".to_string());
        }
        if self.suppress_stream_events_until_turn_complete {
            blockers.push("a cancelled turn is still settling".to_string());
        }
        if self.runtime_turn_status.as_deref() == Some("in_progress") {
            blockers.push("the runtime reports a turn in progress".to_string());
        }
        if self.is_compacting {
            blockers.push("context compaction is running".to_string());
        }
        if self.manual_compaction_queued {
            blockers.push("a manual compaction is queued".to_string());
        }
        if self.is_purging {
            blockers.push("session cleanup is running".to_string());
        }
        blockers
    }

    /// One aligned row per blocking task, bounded to the transcript's content
    /// width. Every column but the summary is ASCII, so padding by character
    /// count matches the rendered width there; the summary is truncated by
    /// display width so CJK text cannot silently double the row.
    fn transition_blocker_task_lines(tasks: &[&TaskPanelEntry]) -> Vec<String> {
        let rows: Vec<(String, String, String, String)> = tasks
            .iter()
            .map(|task| {
                // `-` keeps the column present for rows without a duration,
                // the placeholder `format_task_list` already uses.
                let duration = task
                    .duration_ms
                    .map(codewhale_engine::agent_roster::format_duration)
                    .unwrap_or_else(|| "-".to_string());
                // Panel summaries carry the `shell: ` prefix the Work rows
                // strip; a blocker row names the command, not its source kind.
                let command = task
                    .prompt_summary
                    .strip_prefix("shell: ")
                    .unwrap_or(task.prompt_summary.as_str())
                    .replace(['\n', '\r'], " ");
                // An owned shell names its owner: an unclaimed background
                // command is the case an operator most needs to identify.
                let summary = match task.owner_agent_name.as_deref() {
                    Some(owner) if !owner.trim().is_empty() => {
                        format!("(by {}) {}", owner.trim(), command.trim())
                    }
                    _ => command.trim().to_string(),
                };
                (task.id.clone(), task.status.clone(), duration, summary)
            })
            .collect();
        let id_width = rows
            .iter()
            .map(|row| row.0.chars().count())
            .max()
            .unwrap_or(0);
        let status_width = rows
            .iter()
            .map(|row| row.1.chars().count())
            .max()
            .unwrap_or(0);
        let duration_width = rows
            .iter()
            .map(|row| row.2.chars().count())
            .max()
            .unwrap_or(0);
        let fixed_width = id_width + 2 + status_width + 2 + duration_width + 2;
        let summary_width = TRANSITION_BLOCKER_LINE_WIDTH
            .saturating_sub(fixed_width)
            .max(MIN_TRANSITION_BLOCKER_SUMMARY_WIDTH);
        rows.iter()
            .map(|(id, status, duration, summary)| {
                let summary =
                    codewhale_tui_kit::ui_text::truncate_line_to_width(summary, summary_width);
                format!(
                    "{id:<id_width$}  {status:<status_width$}  {duration:<duration_width$}  {summary}"
                )
            })
            .collect()
    }

    /// Abandon a dispatch still resolving its route or waiting on engine
    /// admission (#6800). Its completion closure then arrives promptly, retires
    /// `dispatch_in_flight` and restores the unsent message through the normal
    /// dispatch-error path. A no-op when no dispatch is outstanding.
    pub fn cancel_in_flight_dispatch(&mut self) {
        crate::tui::ui::restore_preparing_steers(self);
        if let Some(cancel) = self.dispatch_cancel.take() {
            cancel.cancel();
        }
    }

    /// Whether the interface is asking the user to make a decision. Ambient
    /// motion yields across the whole frame while this is true; freezing one
    /// task marker still leaves distracting movement in peripheral vision.
    #[must_use]
    pub fn attention_hold_active(&self) -> bool {
        !self.view_stack.is_empty()
            || self.pending_user_input_prompt.is_some()
            || self
                .task_panel
                .iter()
                .any(|task| matches!(task.status.as_str(), "waiting" | "needs_user"))
    }

    pub fn mark_approval_policy_locked(&mut self) {
        self.approval_policy_locked = true;
        self.approval_policy_root_editable = true;
    }

    pub fn clear_saved_approval_policy_lock(&mut self) {
        if !self.approval_policy_requirements_managed {
            self.approval_policy_locked = false;
            self.approval_policy_root_editable = false;
        }
    }

    /// Submit observer hooks off the terminal event loop. Foreground in hook
    /// configuration still means ordered/awaited within the worker; it no
    /// longer means the UI waits on the child process.
    pub fn submit_hooks(&self, event: HookEvent, context: HookContext) -> Result<(), String> {
        self.hooks.submit_observer(event, context)
    }

    /// Preserve a lost observer event independently of the ordinary status
    /// line. Agent lifecycle handlers immediately post a separate notice
    /// with their normal progress text, so a submission failure belongs in
    /// the toast queue instead of that transient slot.
    pub fn surface_observer_hook_submission_failure(&mut self, error: String) {
        tracing::warn!(target: "hooks", %error, "observer hook was not submitted");
        self.push_status_toast(error, StatusToastLevel::Error, Some(12_000));
        self.needs_redraw = true;
    }

    /// Create a hook context with common fields pre-populated
    pub fn base_hook_context(&self) -> HookContext {
        HookContext::new()
            .with_caller(codewhale_engine::hooks::HookCaller {
                workspace: self.workspace.clone(),
                plugins: Some(self.extension_plugin_view()),
                session_id: self.current_session_id.clone(),
                agent_id: self
                    .agent_focus
                    .as_ref()
                    .map(|focus| focus.agent_id.clone()),
                origin_turn_id: self.runtime_turn_id.clone(),
                origin_call_id: None,
            })
            .with_mode(self.mode.hook_label())
            .with_workspace(self.workspace.clone())
            .with_model(&self.model)
            .with_session_id(self.hooks.session_id())
            .with_tokens(self.session.total_tokens)
    }

    /// Soft cap on [`Self::history`] length. When history exceeds this count,
    /// the oldest cells are folded into a single placeholder to bound memory
    /// and render cost (#399 S2). The cap is generous — 5000 cells is more
    /// than enough to keep the visible transcript intact across sessions.
    pub const HISTORY_SOFT_CAP: usize = 5_000;

    /// Number of oldest cells to fold when the soft cap fires. Folding in
    /// batches amortizes the cost instead of triggering on every push.
    const HISTORY_FOLD_BATCH: usize = 1_000;

    pub fn add_message(&mut self, msg: HistoryCell) {
        // An in-flight tool is bound to a *virtual* index, `history.len() +
        // entry_index`, resolved against `history.len()` at completion time.
        // Growing history here without re-basing those bindings makes each of
        // them silently mean a different cell, so the completion lands on the
        // wrong one and the real row spins forever (#5478 — reproduced by
        // `/rename` mid-turn, but every command that reports a message hits it).
        self.rebase_active_cell_bindings(1);
        let rev = self.fresh_history_revision();
        self.history.push(msg);
        self.history_revisions.push(rev);
        self.history_version = self.history_version.wrapping_add(1);

        // Bound history length: when the soft cap fires, fold the oldest
        // batch into a single ArchivedContext placeholder.
        self.maybe_fold_history();
        let selection_has_range = self
            .viewport
            .transcript_selection
            .ordered_endpoints()
            .is_some_and(|(start, end)| start != end);
        if self.viewport.transcript_scroll.is_at_tail()
            && !self.viewport.transcript_selection.dragging
            && !selection_has_range
            && !self.user_scrolled_during_stream
            // While a worker's transcript owns the conversation area, its
            // pin governs the visible viewport: main-conversation activity
            // must not yank the user's read position in the focused
            // transcript (same stick-to-bottom rule as the main pane).
            && self
                .agent_focus
                .as_ref()
                .is_none_or(|focus| focus.scroll_top.is_none())
        {
            self.scroll_to_bottom();
        }
    }

    /// Add `delta` to the parent-turn session cost and bump the displayed
    /// high-water mark so the footer total never reverses (#244).
    #[cfg(test)]
    pub fn accrue_session_cost(&mut self, delta: f64) {
        self.accrue_session_cost_estimate(CostEstimate::usd_only(delta));
    }

    /// Record what a turn's pricing attempt actually produced.
    ///
    /// Called with the same audit that feeds [`Self::accrue_session_cost_estimate`],
    /// so the completeness counters can never drift from the running total.
    /// Routes that do not meter money at all (OAuth, token plans, local models)
    /// are not counted in either bucket — there is no dollar figure to be
    /// incomplete about.
    pub fn record_turn_cost_audit(&mut self, audit: &codewhale_engine::pricing::TurnCostAudit) {
        // Provenance is recorded for every audited turn, priced or not: knowing
        // *which* row a total was built from is part of explaining the total.
        if let Some(provenance) = audit.provenance.as_ref() {
            self.session
                .cost_pricing_provenances
                .insert(provenance.label().to_string());
        }
        if let Some(defect) = audit.live_pricing_defect.as_ref() {
            if audit.estimate.is_some() {
                self.session
                    .cost_live_pricing_defects
                    .insert(defect.label().to_string());
            } else {
                self.session
                    .cost_live_pricing_unusable_defects
                    .insert(defect.label().to_string());
            }
        }
        // An exactly non-metered route has no dollar figure to be incomplete
        // about, so it joins neither coverage bucket. Everything else does,
        // including a route whose billing basis could not be established.
        if !audit.counts_toward_money_coverage() {
            return;
        }
        for class in &audit.unpriced_classes {
            self.session
                .cost_unpriced_classes
                .insert(class.label().to_string());
        }
        if !audit.usd_priced
            && let Some(reason) = audit.unpriced_reason
        {
            self.session
                .cost_unpriced_reasons
                .insert(reason.label().to_string());
        }
        if !audit.cny_priced {
            self.session.cost_cny_unpriced_reasons.insert(
                audit
                    .unpriced_reason
                    .map_or("currency_not_published", |reason| reason.label())
                    .to_string(),
            );
        }
        if audit.usd_priced {
            self.session.cost_priced_turns = self.session.cost_priced_turns.saturating_add(1);
        } else {
            self.session.cost_unpriced_turns = self.session.cost_unpriced_turns.saturating_add(1);
        }
        if audit.cny_priced {
            self.session.cost_cny_priced_turns =
                self.session.cost_cny_priced_turns.saturating_add(1);
        } else {
            self.session.cost_cny_unpriced_turns =
                self.session.cost_cny_unpriced_turns.saturating_add(1);
        }
    }

    /// Record the route a turn's cost was resolved against, redacted.
    pub fn record_turn_cost_route_receipt(&mut self, receipt: String) {
        // Bound the set so a session that rotates routes cannot grow it without
        // limit; the first 32 distinct routes are more than enough to explain a
        // total, and the cap is reported rather than silently truncating.
        const MAX_ROUTE_RECEIPTS: usize = 32;
        if self.session.cost_route_receipts.len() < MAX_ROUTE_RECEIPTS {
            self.session.cost_route_receipts.insert(receipt);
        } else {
            self.session
                .cost_route_receipts
                .insert("…additional routes not recorded (receipt cap reached)".to_string());
        }
    }

    /// Fold a drained background-cost pool's coverage into the session's.
    ///
    /// The caller has already added `pool.estimate` to the running total; this
    /// adds the counters and provenance that qualify it, from the same drained
    /// value, so the two can never disagree.
    pub fn absorb_background_cost_coverage(
        &mut self,
        pool: &codewhale_engine::cost_status::PendingBackgroundCost,
    ) {
        self.session.cost_priced_turns = self
            .session
            .cost_priced_turns
            .saturating_add(pool.priced_turns);
        self.session.cost_unpriced_turns = self
            .session
            .cost_unpriced_turns
            .saturating_add(pool.unpriced_turns);
        self.session.cost_cny_priced_turns = self
            .session
            .cost_cny_priced_turns
            .saturating_add(pool.cny_priced_turns);
        self.session.cost_cny_unpriced_turns = self
            .session
            .cost_cny_unpriced_turns
            .saturating_add(pool.cny_unpriced_turns);
        for reason in &pool.unpriced_reasons {
            self.session
                .cost_unpriced_reasons
                .insert((*reason).to_string());
        }
        for reason in &pool.cny_unpriced_reasons {
            self.session
                .cost_cny_unpriced_reasons
                .insert((*reason).to_string());
        }
        for class in &pool.unpriced_classes {
            self.session
                .cost_unpriced_classes
                .insert((*class).to_string());
        }
        for provenance in &pool.pricing_provenances {
            self.session
                .cost_pricing_provenances
                .insert((*provenance).to_string());
        }
        for defect in &pool.live_pricing_defects {
            self.session
                .cost_live_pricing_defects
                .insert((*defect).to_string());
        }
        for defect in &pool.live_pricing_unusable_defects {
            self.session
                .cost_live_pricing_unusable_defects
                .insert((*defect).to_string());
        }
        for receipt in &pool.route_receipts {
            self.record_turn_cost_route_receipt(receipt.clone());
        }
    }

    /// Fold one atomic background batch into the live session projection.
    /// Returns whether the batch carried runtime-owned response identities and
    /// therefore needs a fresh durable snapshot (it may have landed after the
    /// ordinary TurnComplete save).
    pub fn absorb_pending_background_cost(
        &mut self,
        pool: &codewhale_engine::cost_status::PendingBackgroundCost,
    ) -> bool {
        let runtime_usage_arrived = !pool.usage_source_fingerprints.is_empty();
        if pool.estimate.is_positive() {
            self.accrue_subagent_cost_estimate(pool.estimate);
        }
        let add = |slot: &mut Option<u64>, tokens: Option<u64>| {
            if let Some(tokens) = tokens {
                *slot = Some(slot.unwrap_or(0).saturating_add(tokens));
            }
        };
        add(
            &mut self.session.subagent_cache_hit_tokens,
            pool.cache_hit_tokens,
        );
        add(
            &mut self.session.subagent_cache_miss_tokens,
            pool.cache_miss_tokens,
        );
        add(
            &mut self.session.subagent_cache_write_tokens,
            pool.cache_write_tokens,
        );
        self.absorb_background_cost_coverage(pool);
        let mut source_arrived = false;
        for record in &pool.source_records {
            match self.absorb_usage_source(record) {
                Ok(changed) => source_arrived |= changed,
                Err(error) => {
                    tracing::warn!(%error, "live usage source projection skipped");
                    self.mark_usage_uncertain("usage_correction_unverified");
                }
            }
        }
        self.session
            .pinned_late_usage_sources
            .extend(pool.pinned_usage_source_fingerprints.iter().cloned());
        self.session
            .subagent_usage_sources
            .extend(pool.usage_source_fingerprints.iter().cloned());
        self.compact_subagent_usage_sources();
        codewhale_engine::cost_status::prune_settled_missing_reasons(
            &self.session.accounted_usage_sources,
            self.session.cost_unpriced_turns,
            self.session.cost_cny_unpriced_turns,
            &mut self.session.cost_unpriced_reasons,
            &mut self.session.cost_cny_unpriced_reasons,
        );
        runtime_usage_arrived || source_arrived
    }

    pub(crate) fn compact_subagent_usage_sources(&mut self) {
        let accounted = &self.session.accounted_usage_sources;
        let pinned = &self.session.pinned_late_usage_sources;
        self.session.subagent_usage_sources.compact_keeping_pinned(
            codewhale_engine::cost_status::MAX_USAGE_SOURCE_FINGERPRINTS,
            |fp| accounted.contains_key(fp) || pinned.contains(fp),
        );
    }

    /// Clear every live cost-coverage counter.
    ///
    /// Used by `/new` and by the session-load path: loading a session must not
    /// leave the previous session's priced/unpriced turns attached to a total
    /// that no longer contains them (#4318).
    pub fn reset_cost_coverage(&mut self) {
        self.session.accounted_usage_sources.clear();
        self.session.pinned_late_usage_sources.clear();
        self.session.cost_priced_turns = 0;
        self.session.cost_unpriced_turns = 0;
        self.session.cost_cny_priced_turns = 0;
        self.session.cost_cny_unpriced_turns = 0;
        self.session.cost_unpriced_reasons.clear();
        self.session.cost_cny_unpriced_reasons.clear();
        self.session.cost_unpriced_classes.clear();
        self.session.cost_pricing_provenances.clear();
        self.session.cost_live_pricing_defects.clear();
        self.session.cost_live_pricing_unusable_defects.clear();
        self.session.cost_route_receipts.clear();
        self.session.cost_coverage_unknown_legacy = false;
    }

    /// Add a dual-currency parent-turn cost estimate.
    pub fn accrue_session_cost_estimate(&mut self, estimate: CostEstimate) {
        let total = CostEstimate {
            usd: self.session.session_cost,
            cny: self.session.session_cost_cny,
        }
        .saturating_add(estimate);
        self.session.session_cost = total.usd;
        self.session.session_cost_cny = total.cny;
        self.refresh_displayed_cost_high_water();
    }

    /// Fold one in-flight model call's priced receipt into the pending-turn
    /// estimate so cost surfaces move during a long agentic turn rather than
    /// only when it completes. The turn's authoritative price still lands via
    /// `accrue_session_cost_estimate` at `TurnComplete`; callers must
    /// `clear_pending_turn_cost` there first so nothing counts twice.
    pub fn accrue_pending_turn_cost_estimate(&mut self, estimate: CostEstimate) {
        let total = CostEstimate {
            usd: self.session.pending_turn_cost,
            cny: self.session.pending_turn_cost_cny,
        }
        .saturating_add(estimate);
        self.session.pending_turn_cost = total.usd;
        self.session.pending_turn_cost_cny = total.cny;
        self.refresh_displayed_cost_high_water();
    }

    /// Drop the in-flight turn's provisional estimate. Called at
    /// `TurnComplete` (any outcome) immediately before the authoritative
    /// cumulative price accrues; the display stays monotonic through the
    /// swap via the high-water mark (#244).
    pub fn clear_pending_turn_cost(&mut self) {
        self.session.pending_turn_cost = 0.0;
        self.session.pending_turn_cost_cny = 0.0;
    }

    /// Add `delta` to the running sub-agent cost and bump the displayed
    /// high-water mark so the footer total never reverses (#244).
    #[cfg(test)]
    pub fn accrue_subagent_cost(&mut self, delta: f64) {
        self.accrue_subagent_cost_estimate(CostEstimate::usd_only(delta));
    }

    /// Add a dual-currency sub-agent/background cost estimate.
    pub fn accrue_subagent_cost_estimate(&mut self, estimate: CostEstimate) {
        let total = CostEstimate {
            usd: self.session.subagent_cost,
            cny: self.session.subagent_cost_cny,
        }
        .saturating_add(estimate);
        self.session.subagent_cost = total.usd;
        self.session.subagent_cost_cny = total.cny;
        self.refresh_displayed_cost_high_water();
    }

    /// Copy current session/subagent cost accumulators into session metadata
    /// for persistence.
    pub(crate) fn copy_cost_to_snapshot(
        &self,
        cost: &mut codewhale_engine::session_manager::SessionCostSnapshot,
    ) {
        cost.session_cost_usd = self.session.session_cost;
        cost.session_cost_cny = self.session.session_cost_cny;
        cost.subagent_cost_usd = self.session.subagent_cost;
        cost.subagent_cost_cny = self.session.subagent_cost_cny;
        cost.displayed_cost_high_water_usd = self.session.displayed_cost_high_water;
        cost.displayed_cost_high_water_cny = self.session.displayed_cost_high_water_cny;
        // Coverage travels with the money it qualifies. A restored total without
        // these fields cannot say what it covers, and its serde defaults read as
        // a *complete* total covering zero turns — so they are persisted together
        // and `coverage_recorded` marks that this writer actually knew (#4318).
        cost.priced_turns = self.session.cost_priced_turns;
        cost.unpriced_turns = self.session.cost_unpriced_turns;
        cost.cny_priced_turns = self.session.cost_cny_priced_turns;
        cost.cny_unpriced_turns = self.session.cost_cny_unpriced_turns;
        cost.unpriced_reasons = self.session.cost_unpriced_reasons.clone();
        cost.cny_unpriced_reasons = self.session.cost_cny_unpriced_reasons.clone();
        cost.unpriced_classes = self.session.cost_unpriced_classes.clone();
        cost.pricing_provenances = self.session.cost_pricing_provenances.clone();
        cost.live_pricing_defects = self.session.cost_live_pricing_defects.clone();
        cost.live_pricing_unusable_defects =
            self.session.cost_live_pricing_unusable_defects.clone();
        cost.route_receipts = self.session.cost_route_receipts.clone();
        cost.usage_source_fingerprints = self.session.subagent_usage_sources.clone();
        cost.pinned_late_usage_fingerprints = self.session.pinned_late_usage_sources.clone();
        // A session restored as legacy-unknown stays unknown when re-saved:
        // re-writing it as "recorded" would launder the missing evidence into an
        // apparently complete zero.
        cost.coverage_recorded = !self.session.cost_coverage_unknown_legacy;
        cost.accounted_usage_sources = self.session.accounted_usage_sources.clone();
    }

    pub(crate) fn restore_cost_snapshot(
        &mut self,
        cost: &codewhale_engine::session_manager::SessionCostSnapshot,
    ) {
        let parent = CostEstimate {
            usd: cost.session_cost_usd,
            cny: cost.session_cost_cny,
        }
        .sanitized();
        let auxiliary = CostEstimate {
            usd: cost.subagent_cost_usd,
            cny: cost.subagent_cost_cny,
        }
        .sanitized();
        self.session.session_cost = parent.usd;
        self.session.session_cost_cny = parent.cny;
        self.session.subagent_cost = auxiliary.usd;
        self.session.subagent_cost_cny = auxiliary.cny;
        self.session.subagent_usage_sources = cost.usage_source_fingerprints.clone();
        self.session.pinned_late_usage_sources = cost.pinned_late_usage_fingerprints.clone();
        self.session.accounted_usage_sources = cost.accounted_usage_sources.clone();
        self.session.cost_priced_turns = cost.priced_turns;
        self.session.cost_unpriced_turns = cost.unpriced_turns;
        self.session.cost_cny_priced_turns = cost.cny_priced_turns;
        self.session.cost_cny_unpriced_turns = cost.cny_unpriced_turns;
        self.session.cost_unpriced_reasons = cost.unpriced_reasons.clone();
        self.session.cost_cny_unpriced_reasons = cost.cny_unpriced_reasons.clone();
        self.session.cost_unpriced_classes = cost.unpriced_classes.clone();
        self.session.cost_pricing_provenances = cost.pricing_provenances.clone();
        self.session.cost_live_pricing_defects = cost.live_pricing_defects.clone();
        self.session.cost_live_pricing_unusable_defects =
            cost.live_pricing_unusable_defects.clone();
        self.session.cost_route_receipts = cost.route_receipts.clone();
        self.session.cost_coverage_unknown_legacy = cost.coverage_is_legacy_unknown();
        self.session.displayed_cost_high_water = self
            .session
            .displayed_cost_high_water
            .max(cost.displayed_cost_high_water_usd)
            .max(parent.usd + auxiliary.usd);
        self.session.displayed_cost_high_water_cny = self
            .session
            .displayed_cost_high_water_cny
            .max(cost.displayed_cost_high_water_cny)
            .max(parent.cny + auxiliary.cny);
    }

    pub(crate) fn mark_usage_uncertain(&mut self, reason: &'static str) {
        if self
            .session
            .cost_unpriced_reasons
            .insert(reason.to_string())
        {
            self.session.cost_unpriced_turns = self.session.cost_unpriced_turns.saturating_add(1);
        }
        if self
            .session
            .cost_cny_unpriced_reasons
            .insert(reason.to_string())
        {
            self.session.cost_cny_unpriced_turns =
                self.session.cost_cny_unpriced_turns.saturating_add(1);
        }
    }

    pub(crate) fn absorb_usage_source(
        &mut self,
        record: &codewhale_engine::cost_status::RuntimeUsageRecord,
    ) -> Result<bool, String> {
        if codewhale_engine::cost_status::is_usage_source_retired(
            codewhale_engine::cost_status::scope_token(),
            &record.source_id,
        ) {
            return Ok(false);
        }
        let key = codewhale_engine::cost_status::usage_source_fingerprint(&record.source_id);
        let previous = self.session.accounted_usage_sources.get(&key).cloned();
        let mut cost = codewhale_engine::session_manager::SessionCostSnapshot::default();
        self.copy_cost_to_snapshot(&mut cost);
        if previous
            .as_ref()
            .is_some_and(|previous| previous.record == *record)
        {
            return Ok(false);
        }
        let (old, new) = cost
            .project_usage_record(record)
            .map_err(|error| error.to_string())?;
        if old == 0 && new == 0 && cost.accounted_usage_sources.get(&key) == previous.as_ref() {
            return Ok(false);
        }
        self.restore_cost_snapshot(&cost);
        let next_usage = &record.usage.usage;
        let old_usage = previous
            .as_ref()
            .map(|previous| &previous.record.usage.usage);
        let replace = |total: &mut u32, old: u32, new: u32| {
            *total = total.saturating_sub(old).saturating_add(new);
        };
        replace(
            &mut self.session.total_tokens,
            u32::try_from(old).unwrap_or(u32::MAX),
            u32::try_from(new).unwrap_or(u32::MAX),
        );
        replace(
            &mut self.session.total_conversation_tokens,
            u32::try_from(old).unwrap_or(u32::MAX),
            u32::try_from(new).unwrap_or(u32::MAX),
        );
        let replace_breakdown = |total: &mut u32, old: u32, new: u32| {
            *total = if new >= old {
                total.saturating_add(new - old)
            } else {
                total.saturating_sub(old - new)
            };
        };
        replace_breakdown(
            &mut self.session.total_input_tokens,
            old_usage.map_or(0, |usage| usage.input_tokens),
            next_usage.input_tokens,
        );
        replace_breakdown(
            &mut self.session.total_output_tokens,
            old_usage.map_or(0, |usage| usage.output_tokens),
            next_usage.output_tokens,
        );
        let before = old_usage.map(codewhale_engine::pricing::token_usage_for_pricing);
        let after = codewhale_engine::pricing::token_usage_for_pricing(next_usage);
        replace_breakdown(
            &mut self.session.total_cache_hit_tokens,
            before.as_ref().map_or(0, |usage| {
                u32::try_from(usage.cache_read).unwrap_or(u32::MAX)
            }),
            u32::try_from(after.cache_read).unwrap_or(u32::MAX),
        );
        replace_breakdown(
            &mut self.session.total_cache_miss_tokens,
            before
                .as_ref()
                .map_or(0, |usage| u32::try_from(usage.input).unwrap_or(u32::MAX)),
            u32::try_from(after.input).unwrap_or(u32::MAX),
        );
        replace_breakdown(
            &mut self.session.total_cache_write_tokens,
            before.as_ref().map_or(0, |usage| {
                u32::try_from(usage.cache_write).unwrap_or(u32::MAX)
            }),
            u32::try_from(after.cache_write).unwrap_or(u32::MAX),
        );
        self.needs_redraw = true;
        Ok(true)
    }

    pub fn sync_cost_to_metadata(
        &self,
        metadata: &mut codewhale_engine::session_manager::SessionMetadata,
    ) {
        self.copy_cost_to_snapshot(&mut metadata.cost);
        // Persist cumulative turn duration so the footer "worked" chip
        // survives session save/restore (#2038).
        metadata.cumulative_turn_secs = self.cumulative_turn_duration.as_secs();
    }

    /// Recompute the displayed cost high-water mark. Called any time a cost
    /// counter is mutated; never decreases.
    pub fn refresh_displayed_cost_high_water(&mut self) {
        let current = CostEstimate {
            usd: self.session.session_cost,
            cny: self.session.session_cost_cny,
        }
        .saturating_add(CostEstimate {
            usd: self.session.pending_turn_cost,
            cny: self.session.pending_turn_cost_cny,
        })
        .saturating_add(CostEstimate {
            usd: self.session.subagent_cost,
            cny: self.session.subagent_cost_cny,
        });
        if current.usd > self.session.displayed_cost_high_water {
            self.session.displayed_cost_high_water = current.usd;
        }
        if current.cny > self.session.displayed_cost_high_water_cny {
            self.session.displayed_cost_high_water_cny = current.cny;
        }
    }

    /// Read the visible session+sub-agent cost. Guaranteed monotonic across
    /// reconciliation events (cache adjustments, provisional → final swaps)
    /// for the lifetime of one session (#244).
    #[cfg(test)]
    pub fn displayed_session_cost(&self) -> f64 {
        self.displayed_session_cost_for_currency(CostCurrency::Usd)
    }

    /// Read the visible session+sub-agent cost in the chosen currency.
    pub fn displayed_session_cost_for_currency(&self, currency: CostCurrency) -> f64 {
        match self.cost_display_currency(currency) {
            CostCurrency::Usd => {
                let current = CostEstimate {
                    usd: self.session.session_cost,
                    cny: 0.0,
                }
                .saturating_add(CostEstimate {
                    usd: self.session.pending_turn_cost,
                    cny: 0.0,
                })
                .saturating_add(CostEstimate {
                    usd: self.session.subagent_cost,
                    cny: 0.0,
                })
                .usd;
                current.max(self.session.displayed_cost_high_water)
            }
            CostCurrency::Cny => {
                let current = CostEstimate {
                    usd: 0.0,
                    cny: self.session.session_cost_cny,
                }
                .saturating_add(CostEstimate {
                    usd: 0.0,
                    cny: self.session.pending_turn_cost_cny,
                })
                .saturating_add(CostEstimate {
                    usd: 0.0,
                    cny: self.session.subagent_cost_cny,
                })
                .cny;
                current.max(self.session.displayed_cost_high_water_cny)
            }
        }
    }

    /// The session's own display share: settled turns plus the in-flight
    /// turn's provisional estimate (the running turn's money is session
    /// money, so the sidebar breakdown keeps summing to the displayed total
    /// mid-turn).
    pub fn session_cost_for_currency(&self, currency: CostCurrency) -> f64 {
        match self.cost_display_currency(currency) {
            CostCurrency::Usd => self.session.session_cost + self.session.pending_turn_cost,
            CostCurrency::Cny => self.session.session_cost_cny + self.session.pending_turn_cost_cny,
        }
    }

    pub fn subagent_cost_for_currency(&self, currency: CostCurrency) -> f64 {
        match self.cost_display_currency(currency) {
            CostCurrency::Usd => self.session.subagent_cost,
            CostCurrency::Cny => self.session.subagent_cost_cny,
        }
    }

    pub fn format_cost_amount(&self, amount: f64) -> String {
        codewhale_engine::pricing::format_cost_amount(
            amount,
            self.cost_display_currency(self.cost_currency),
        )
    }

    /// A [`CostEstimate`] in the session's display currency — the same rule
    /// `format_cost_amount` applies, so a turn receipt and the session total
    /// never disagree on `$` versus `¥`.
    pub fn format_cost_estimate(&self, estimate: CostEstimate) -> String {
        codewhale_engine::pricing::format_cost_estimate(
            estimate,
            self.cost_display_currency(self.cost_currency),
        )
    }

    /// Price is one number, everywhere (design §2.11 item 5): the session
    /// cost as the price view and status surface print it — money routes print
    /// exact or estimated dollars (or `$0.00` before spending), while
    /// subscription, local, and unpriced sessions say `unknown` rather than
    /// printing plan names, `"local"`, or an invented zero.
    pub(crate) fn status_cost_label(&self) -> Option<String> {
        use codewhale_engine::route_billing::UsageChip;
        match self.cumulative_usage_chip() {
            UsageChip::Money(_) | UsageChip::Hidden => None,
            UsageChip::PricedSubtotal { amount, .. } => Some(amount),
            UsageChip::Allowance { .. } | UsageChip::Local | UsageChip::Unknown(_) => Some(
                codewhale_localization::tr(
                    self.ui_locale,
                    codewhale_localization::MessageId::CmdCostUnknownValue,
                )
                .into_owned(),
            ),
        }
    }

    #[must_use]
    pub fn session_cost_label(&self) -> String {
        self.status_cost_label().unwrap_or_else(|| {
            self.format_cost_amount(self.displayed_session_cost_for_currency(self.cost_currency))
        })
    }

    pub(crate) fn cost_display_currency(&self, currency: CostCurrency) -> CostCurrency {
        if currency == CostCurrency::Cny
            && self.session.cost_cny_priced_turns == 0
            && self.session.cost_priced_turns > 0
        {
            CostCurrency::Usd
        } else {
            currency
        }
    }

    /// Fold the oldest [`Self::HISTORY_FOLD_BATCH`] cells into a single
    /// `ArchivedContext` placeholder when history exceeds the soft cap.
    /// Called from [`Self::add_message`]; the caller is responsible for
    /// also removing the folded range from any auxiliary per-cell maps.
    fn maybe_fold_history(&mut self) {
        if self.history.len() <= Self::HISTORY_SOFT_CAP {
            return;
        }

        let fold_count = Self::HISTORY_FOLD_BATCH.min(self.history.len());
        // Don't fold into the very last cell(s) — keep a buffer of
        // non-folded cells so the visible transcript tail stays intact.
        let keep_tail = Self::HISTORY_SOFT_CAP.saturating_sub(Self::HISTORY_FOLD_BATCH);
        if self.history.len().saturating_sub(fold_count) < keep_tail {
            return;
        }

        // Gather the range of cell indices we are folding.
        let folded: Vec<HistoryCell> = self.history.drain(..fold_count).collect();
        let folded_revs: Vec<u64> = self.history_revisions.drain(..fold_count).collect();
        let _ = folded_revs; // revisions are discarded with the cells

        // Shift all per-cell index maps down by `fold_count`.
        self.shift_history_maps_down(fold_count);

        // Build a single placeholder cell summarizing the folded range.
        let total_folded = folded.len();
        let summary = format!(
            "{total_folded} older transcript cells folded to bound memory. \
             Use /sessions to load a prior session snapshot if needed."
        );
        let placeholder = HistoryCell::ArchivedContext {
            level: 0,
            range: format!("cells 0-{}", total_folded.saturating_sub(1)),
            tokens: String::new(),
            density: String::new(),
            model: String::new(),
            timestamp: String::new(),
            summary,
        };

        // Insert the placeholder at the front.
        let rev = self.fresh_history_revision();
        self.history.insert(0, placeholder);
        self.history_revisions.insert(0, rev);
        self.transcript_identity_epoch = self.transcript_identity_epoch.wrapping_add(1);
        self.history_version = self.history_version.wrapping_add(1);
        self.needs_redraw = true;
    }

    /// Remap every per-cell history index after `maybe_fold_history` removes
    /// the first `n` cells and inserts one placeholder at index 0: an index
    /// `>= n` becomes `index - n + 1`; an index inside the folded range is
    /// dropped.
    fn shift_history_maps_down(&mut self, n: usize) {
        let remap = |idx: usize| idx.checked_sub(n).map(|kept| kept + 1);
        self.completed_assistant_outputs
            .retain_mut(|receipt| match remap(receipt.history_index) {
                Some(idx) => {
                    receipt.history_index = idx;
                    true
                }
                None => false,
            });
        self.tool_cells.retain(|_, idx| match remap(*idx) {
            Some(new) => {
                *idx = new;
                true
            }
            None => false,
        });
        self.pending_thinking_translation_cells
            .retain(|_, idx| match remap(*idx) {
                Some(new) => {
                    *idx = new;
                    true
                }
                None => false,
            });
        self.tool_details_by_cell = std::mem::take(&mut self.tool_details_by_cell)
            .into_iter()
            .filter_map(|(idx, detail)| remap(idx).map(|idx| (idx, detail)))
            .collect();
        self.context_references_by_cell = std::mem::take(&mut self.context_references_by_cell)
            .into_iter()
            .filter_map(|(idx, refs)| remap(idx).map(|idx| (idx, refs)))
            .collect();
        self.submit_rewrites_by_cell = std::mem::take(&mut self.submit_rewrites_by_cell)
            .into_iter()
            .filter_map(|(idx, recorded)| remap(idx).map(|idx| (idx, recorded)))
            .collect();
        self.rebuild_session_context_references();
        self.subagent_card_index.retain(|_, idx| match remap(*idx) {
            Some(new) => {
                *idx = new;
                true
            }
            None => false,
        });
        self.last_fanout_card_index = self.last_fanout_card_index.and_then(remap);
        self.collapsed_cells = std::mem::take(&mut self.collapsed_cells)
            .into_iter()
            .filter_map(remap)
            .collect();
        self.cell_folds.clear();
        self.expanded_tool_runs = std::mem::take(&mut self.expanded_tool_runs)
            .into_iter()
            .filter_map(remap)
            .collect();
        self.turn_work_durations = std::mem::take(&mut self.turn_work_durations)
            .into_iter()
            .filter_map(|(idx, duration)| remap(idx).map(|idx| (idx, duration)))
            .collect();
        self.turn_durations_revision = self.turn_durations_revision.wrapping_add(1);
        self.active_turn_user_index = self.active_turn_user_index.and_then(remap);
        self.collapsed_cell_map.clear();
        self.streaming_message_index = self.streaming_message_index.and_then(remap);
        // The pinned header names a cell by history index, so folding must
        // carry it along with every other per-cell map: an unremapped index
        // would make a click jump to whatever now sits on the stale position.
        // A prompt inside the folded range has no line left to return to, so
        // the pin drops rather than pointing at the placeholder.
        self.viewport.pinned_prompt_message = self.viewport.pinned_prompt_message.and_then(remap);
        self.streaming_source_receipt = None;
        self.ocean_turn_history_start = self.ocean_turn_history_start.saturating_sub(n) + 1;
        self.ocean_receipt_settle_start = self
            .ocean_receipt_settle_start
            .map(|idx| idx.saturating_sub(n) + 1);
    }

    /// The name a sub-agent was dispatched under, when it has one (#5287).
    ///
    /// `SubAgentResult::name` carries the session name, which the manager
    /// seeds with the agent id and only replaces when the dispatch supplied a
    /// name. An id is a lookup handle, never the identity an operator
    /// dispatched by, so it is reported as absent here.
    fn agent_session_name(&self, agent_id: &str) -> Option<String> {
        let agent = self
            .subagent_cache
            .iter()
            .find(|agent| agent.agent_id == agent_id)?;
        let name = agent.name.trim();
        (!name.is_empty() && name != agent.agent_id).then(|| name.to_string())
    }

    /// `true` for the `Agent N` counter placeholder assigned before a child's
    /// dispatch metadata arrives. Placeholders are the only label that may be
    /// upgraded once the child's identity is observed.
    pub(crate) fn is_agent_counter_placeholder(label: &str) -> bool {
        label
            .strip_prefix("Agent ")
            .is_some_and(|n| !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit()))
    }

    /// The engine's name for an agent (#6565): resolved from the manager
    /// snapshot when there is one, else from the name its spawn or completion
    /// event carried. `None` only for a progress-only agent whose identity has
    /// not arrived yet, so the caller falls back to a counter placeholder.
    fn engine_agent_name(&self, agent_id: &str) -> Option<String> {
        self.subagent_cache
            .iter()
            .find(|agent| agent.agent_id == agent_id)
            .map(codewhale_engine::tools::subagent::subagent_result_display_name)
            .or_else(|| {
                self.agent_progress_meta
                    .get(agent_id)
                    .and_then(|meta| meta.display_name.clone())
            })
            .or_else(|| {
                self.current_agent_roster()
                    .iter()
                    .find(|row| row.worker_id == agent_id)
                    .map(|row| row.display_name.clone())
            })
            .map(|name| name.trim().to_string())
            .filter(|name| !name.is_empty() && name != agent_id)
    }

    /// The engine's name, made unique among the labels already shown: two
    /// parallel "review" tasks read "review" and "review · 2", the only thing
    /// the TUI adds to the engine's name.
    fn resolved_identity_label(&mut self, agent_id: &str) -> Option<String> {
        let name = self.engine_agent_name(agent_id)?;
        let shown_by_another = |candidate: &str| {
            self.agent_label_map
                .iter()
                .any(|(id, shown)| id != agent_id && shown == candidate)
        };
        let mut unique = name.clone();
        let mut sequence = 1u64;
        while shown_by_another(&unique) {
            sequence += 1;
            unique = format!("{name} · {sequence}");
        }
        Some(unique)
    }

    fn next_agent_placeholder(&mut self) -> String {
        self.agent_counter = self.agent_counter.saturating_add(1);
        format!("Agent {}", self.agent_counter)
    }

    /// The name this agent was *given*: its workflow task label or another
    /// explicit nickname, else its dispatch (session) name. `None` for an
    /// agent that goes by its role, so a surface can fall back to its own
    /// placeholder (a generated whale name on the sidebar).
    pub(crate) fn agent_given_name(&self, agent_id: &str) -> Option<String> {
        let agent = self
            .subagent_cache
            .iter()
            .find(|agent| agent.agent_id == agent_id)?;
        codewhale_engine::tools::subagent::explicit_nickname(agent_id, agent.nickname.as_deref())
            .map(str::to_string)
            .or_else(|| self.agent_session_name(agent_id))
    }

    /// #3030: return the stable user-facing label for an agent id. Labels are
    /// resolved from the child's own identity and never downgraded once set;
    /// only the generic `Agent N` placeholder upgrades when dispatch metadata
    /// arrives. A raw agent id is never used as a label.
    pub(crate) fn ensure_agent_label(&mut self, agent_id: &str) -> String {
        let existing = self.agent_label_map.get(agent_id).cloned();
        if let Some(existing) = existing {
            if !Self::is_agent_counter_placeholder(&existing) {
                return existing;
            }
            // Upgrade a placeholder only once identity metadata is available.
            if let Some(label) = self.resolved_identity_label(agent_id) {
                self.agent_label_map
                    .insert(agent_id.to_string(), label.clone());
                return label;
            }
            return existing;
        }
        let label = self
            .resolved_identity_label(agent_id)
            .unwrap_or_else(|| self.next_agent_placeholder());
        self.agent_label_map
            .insert(agent_id.to_string(), label.clone());
        label
    }

    /// #3030: read-only label lookup with raw-id fallback for agents the
    /// label map has never seen.
    pub(crate) fn agent_display_label(&self, agent_id: &str) -> String {
        self.agent_label_map
            .get(agent_id)
            .cloned()
            .unwrap_or_else(|| agent_id.to_string())
    }

    pub fn mark_history_updated(&mut self) {
        self.history_version = self.history_version.wrapping_add(1);
        // Resync per-cell revisions to history.len(). This is the
        // "I-don't-know-which-cell-changed" path: if cells were appended in
        // bulk (e.g. session resume, compaction), every new cell gets a
        // fresh revision; if cells were removed, drop trailing revs. We
        // intentionally do NOT bump revisions for indices that already had
        // one — the cache will reuse those. Callers that mutate a specific
        // cell's content must call `bump_history_cell(idx)` instead.
        self.resync_history_revisions();
        self.needs_redraw = true;
    }

    /// Invalidate only transcript rows whose visible liveness marker is
    /// time-based. Animation redraws must not churn settled history, but they
    /// do need fresh cache keys for running history and active-cell entries.
    pub(crate) fn mark_live_motion_updated(&mut self) {
        self.mark_live_motion_updated_inner(true);
    }

    /// Invalidate only committed live rows. The translation placeholder path
    /// already bumps the whole active-cell cache when it changes, so the UI
    /// uses this narrower path to avoid bumping that revision twice.
    pub(crate) fn mark_live_history_motion_updated(&mut self) {
        self.mark_live_motion_updated_inner(false);
    }

    fn mark_live_motion_updated_inner(&mut self, invalidate_active_cell: bool) {
        self.resync_history_revisions();
        let live_history_indices: Vec<usize> = self
            .history
            .iter()
            .enumerate()
            .filter_map(|(index, cell)| cell.has_live_motion().then_some(index))
            .collect();
        for index in live_history_indices {
            let previous_revision = self.history_revisions.get(index).copied();
            let streaming_content_len = (self.streaming_message_index == Some(index))
                .then(|| match self.history.get(index) {
                    Some(HistoryCell::Assistant {
                        content,
                        streaming: true,
                    }) => Some(content.len()),
                    _ => None,
                })
                .flatten();
            let revision = self.fresh_history_revision();
            if let Some(slot) = self.history_revisions.get_mut(index) {
                *slot = revision;
            }
            if let (Some(previous_revision), Some(content_len)) =
                (previous_revision, streaming_content_len)
            {
                let from_revision = self
                    .streaming_source_receipt
                    .filter(|receipt| {
                        receipt.cell_index == index && receipt.to_revision == previous_revision
                    })
                    .map_or(previous_revision, |receipt| receipt.from_revision);
                self.streaming_source_receipt =
                    Some(crate::tui::transcript::StreamingSourceReceipt {
                        cell_index: index,
                        from_revision,
                        to_revision: revision,
                        content_len,
                    });
            }
        }

        let active_has_live_motion = self
            .active_cell
            .as_ref()
            .is_some_and(|active| active.entries().iter().any(HistoryCell::has_live_motion));
        if invalidate_active_cell && active_has_live_motion {
            self.active_cell_revision = self.active_cell_revision.wrapping_add(1);
            if let Some(active) = self.active_cell.as_mut() {
                active.bump_revision();
            }
        }

        self.history_version = self.history_version.wrapping_add(1);
        self.needs_redraw = true;
    }

    /// Issue a fresh, monotonically increasing revision counter for a new
    /// history cell. Wrapping is acceptable — collisions are astronomically
    /// rare and at worst trigger one extra re-render.
    fn fresh_history_revision(&mut self) -> u64 {
        let rev = self.next_history_revision;
        self.next_history_revision = self.next_history_revision.wrapping_add(1);
        rev
    }

    /// Bring `history_revisions` back into shape (`history_revisions.len() ==
    /// history.len()`). Pushes fresh revs for newly appended cells, truncates
    /// for cells that were removed. **Does not** invalidate existing entries.
    pub fn resync_history_revisions(&mut self) {
        if self.history_revisions.len() < self.history.len() {
            let needed = self.history.len() - self.history_revisions.len();
            for _ in 0..needed {
                let rev = self.fresh_history_revision();
                self.history_revisions.push(rev);
            }
        } else if self.history_revisions.len() > self.history.len() {
            self.history_revisions.truncate(self.history.len());
        }
    }

    /// Bump the revision counter of a single history cell so the transcript
    /// cache re-renders it on the next frame. Use this whenever a cell's
    /// content (e.g. a streaming Assistant body) is mutated in place.
    pub fn bump_history_cell(&mut self, idx: usize) {
        // Resync first in case callers mutated `history` directly without
        // pushing through `add_message`. After resync, the index is valid
        // (or out of bounds — in which case there's nothing to bump).
        self.resync_history_revisions();
        if self
            .streaming_source_receipt
            .is_some_and(|receipt| receipt.cell_index == idx)
        {
            self.streaming_source_receipt = None;
        }
        if let Some(rev) = self.history_revisions.get_mut(idx) {
            let new_rev = self.next_history_revision;
            self.next_history_revision = self.next_history_revision.wrapping_add(1);
            *rev = new_rev;
        }
        self.history_version = self.history_version.wrapping_add(1);
        self.needs_redraw = true;
    }

    /// Append a single history cell, allocating a fresh per-cell revision.
    /// Equivalent to `add_message` but exposed as a generic alias so call
    /// sites currently doing `app.history.push(...)` followed by
    /// `app.mark_history_updated()` can collapse to one helper.
    pub fn push_history_cell(&mut self, cell: HistoryCell) {
        self.rebase_active_cell_bindings(1);
        let rev = self.fresh_history_revision();
        self.history.push(cell);
        self.history_revisions.push(rev);
        self.history_version = self.history_version.wrapping_add(1);
        self.maybe_fold_history();
        self.needs_redraw = true;
    }

    /// Append a batch of history cells, allocating fresh revisions.
    pub fn extend_history<I>(&mut self, cells: I)
    where
        I: IntoIterator<Item = HistoryCell>,
    {
        for cell in cells {
            self.rebase_active_cell_bindings(1);
            let rev = self.fresh_history_revision();
            self.history.push(cell);
            self.history_revisions.push(rev);
        }
        self.maybe_fold_history();
        self.history_version = self.history_version.wrapping_add(1);
        self.needs_redraw = true;
    }

    pub(crate) fn adopt_session_mutation(&mut self, metadata: &SessionMetadata) {
        if self.current_session_id.as_deref() == Some(metadata.id.as_str())
            && let Some(mutation) = metadata.native_mutation_observation.as_ref()
            && let Some(receipt) = self.session_write_receipt.as_ref()
            && let Ok(receipt) = receipt.adopt_mutation(mutation)
        {
            self.session_write_receipt = Some(receipt);
        }
    }

    pub(crate) fn owns_session_projection(
        &self,
        source: Option<&codewhale_engine::core::ops::SessionSnapshotSource>,
    ) -> bool {
        self.session_write_owner
            .as_ref()
            .zip(source)
            .is_some_and(|(owner, source)| owner.matches_source(source))
    }

    pub(crate) fn session_sync_control(&mut self) -> codewhale_engine::core::ops::SessionControlId {
        let id = codewhale_engine::core::ops::SessionControlId::new();
        self.session_write_owner =
            Some(codewhale_engine::session_manager::SessionWriteOwner::Control(id.clone()));
        id
    }

    pub(crate) fn agent_preset(&self) -> Option<String> {
        self.conversation_mode.clone()
    }

    pub(crate) fn conversation_mode_locked(&self) -> bool {
        !self.api_messages.is_empty()
            || self.is_loading
            || !self.queued_messages.is_empty()
            || self.queued_draft.is_some()
            || self.pending_fresh_session.is_some()
    }

    pub(crate) fn install_conversation_mode(
        &mut self,
        stored: Option<String>,
        unavailable: Option<String>,
    ) {
        self.conversation_mode = stored;
        self.conversation_mode_unavailable = unavailable;
        self.needs_redraw = true;
    }

    pub(crate) fn conversation_mode_label(&self) -> Option<String> {
        crate::tui::conversation_mode::label(
            self.ui_locale,
            self.conversation_mode.as_deref(),
            self.conversation_mode_unavailable.as_deref(),
            None,
        )
    }

    pub(crate) fn install_session_role(
        &mut self,
        role: Option<codewhale_engine::session_roles::SessionRole>,
    ) {
        self.session_role = role;
        self.needs_redraw = true;
    }

    /// A role is fixed once the conversation has its first message, the same
    /// boundary conversation modes use.
    pub(crate) fn session_role_locked(&self) -> bool {
        self.conversation_mode_locked()
    }

    /// One line describing the installed role for `/role`.
    pub(crate) fn session_role_summary(&self) -> String {
        match self.session_role.as_ref() {
            Some(role) => format!(
                "{} ({}){}",
                role.display_name.as_deref().unwrap_or(role.id.as_str()),
                role.id,
                role.source_path
                    .as_ref()
                    .map(|path| format!(" · {}", path.display()))
                    .unwrap_or_else(|| " · inline".to_string()),
            ),
            None => "(none)".to_string(),
        }
    }

    pub(crate) fn set_current_session_id(&mut self, session_id: Option<String>) {
        if self.current_session_id != session_id {
            self.view_stack.remove_owned_evidence_pagers();
            self.mcp_announced_problems.clear();
            self.session_write_receipt = None;
            self.session_write_owner = None;
            self.subagent_cache.clear();
            self.subagent_terminal_seen_at.clear();
            self.subagent_cache_received_at = None;
            self.agent_progress.clear();
            self.agent_progress_meta.clear();
            self.subagent_card_index.clear();
            self.last_fanout_card_index = None;
            self.pending_subagent_dispatch = None;
            self.agent_activity_started_at = None;
            self.agent_counter = 0;
            self.agent_label_map.clear();
            self.agent_focus = None;
            self.agent_scroll_positions.clear();
            self.live_shell_previews.clear();
            self.agent_queued_follow_ups.clear();
            self.agent_roster.clear();
            self.agent_roster_session_id = None;
            self.agent_roster_print_requested = false;
            self.coordination_detail = None;
            self.fleet_board.clear();
            self.work_surface.reset_session_state(session_id.as_deref());
        }
        self.current_session_id = session_id;
    }

    /// Clear the history and its session-scoped side indexes. Used by /clear,
    /// session reset, and other "wipe and reload" flows.
    pub fn clear_history(&mut self) {
        self.view_stack.remove_owned_evidence_pagers();
        self.history.clear();
        self.history_revisions.clear();
        self.completed_assistant_outputs.clear();
        self.pending_plan_handoff = None;
        self.context_references_by_cell.clear();
        self.session_context_references.clear();
        self.session_artifacts.clear();
        self.session_turn_outcomes.clear();
        self.delegated_writes.clear();
        self.prune_transcript_index_state(0);
        self.history_version = self.history_version.wrapping_add(1);
        self.needs_redraw = true;
    }

    /// Record one user-visible assistant message after its typed completion
    /// boundary. Interrupted salvage never calls this path.
    pub(crate) fn record_completed_assistant_output(&mut self, history_index: usize, text: &str) {
        if text.trim().is_empty() {
            return;
        }
        if let Some(receipt) = self
            .completed_assistant_outputs
            .iter_mut()
            .find(|receipt| receipt.history_index == history_index)
        {
            receipt.text = text.to_string();
            return;
        }
        self.completed_assistant_outputs
            .push(CompletedAssistantOutputReceipt {
                history_index,
                text: text.to_string(),
            });
    }

    pub(crate) fn extend_restored_history(&mut self, message: &Message, cells: Vec<HistoryCell>) {
        if message.role == "assistant" {
            let base = self.history.len();
            self.completed_assistant_outputs
                .extend(
                    cells
                        .iter()
                        .enumerate()
                        .filter_map(|(offset, cell)| match cell {
                            HistoryCell::Assistant {
                                content,
                                streaming: false,
                            } if !content.trim().is_empty() => {
                                Some(CompletedAssistantOutputReceipt {
                                    history_index: base + offset,
                                    text: content.clone(),
                                })
                            }
                            _ => None,
                        }),
                );
        }
        self.extend_history(cells);
    }

    pub(crate) fn completed_assistant_output_receipt(&self) -> Option<&str> {
        self.completed_assistant_outputs
            .iter()
            .rev()
            .find(|receipt| !receipt.text.trim().is_empty())
            .map(|receipt| receipt.text.as_str())
    }

    /// Freeze only output completed inside this turn's transcript boundary.
    /// Restored/older receipts cannot cause a new hand-off.
    pub(crate) fn prepare_plan_handoff(
        &mut self,
        status: codewhale_engine::core::events::TurnOutcomeStatus,
        turn_id: Option<&str>,
        has_open_todos: bool,
    ) -> Option<String> {
        let receipt = self
            .completed_assistant_outputs
            .iter()
            .rev()
            .find(|receipt| {
                receipt.history_index >= self.ocean_turn_history_start
                    && receipt.history_index < self.history.len()
            });
        if !crate::tui::plan_handoff::plan_ready(
            self.mode,
            status,
            receipt.map(|receipt| receipt.text.as_str()),
        ) {
            return None;
        }
        let session_id = self.current_session_id.as_ref()?;
        let turn_id = turn_id.filter(|id| self.runtime_turn_id.as_deref() == Some(*id))?;
        if self.pending_plan_handoff.is_some() {
            return None;
        }
        let request_id = format!(
            "{}:{}:{}:{}",
            crate::tui::plan_handoff::REQUEST_ID,
            session_id.len(),
            session_id,
            turn_id
        );
        self.pending_plan_handoff = Some(crate::tui::plan_handoff::PendingPlanHandoff {
            request_id: request_id.clone(),
            session_id: session_id.clone(),
            turn_id: turn_id.to_string(),
            history_start: self.ocean_turn_history_start,
            transcript_epoch: self.transcript_identity_epoch,
            text: receipt?.text.clone(),
            // Only successful typed receipts inside this turn can preserve a
            // checklist. Tool evidence can outlive UI-initiated dispatch.
            has_current_checklist: has_open_todos
                && self.history.get(self.ocean_turn_history_start..).is_some_and(|cells| {
                    cells.iter().any(|cell| {
                        matches!(cell, HistoryCell::Tool(crate::tui::history::ToolCell::Generic(tool))
                            if tool.status == crate::tui::history::ToolStatus::Success
                                && crate::tui::history::is_checklist_tool_name(&tool.name))
                    })
                }),
            seeded_todo_id: None,
        });
        Some(request_id)
    }

    pub(crate) fn plan_handoff_is_current(
        &self,
        plan: &crate::tui::plan_handoff::PendingPlanHandoff,
        request_id: &str,
    ) -> bool {
        plan.request_id == request_id
            && self.current_session_id.as_deref() == Some(plan.session_id.as_str())
            && self.runtime_turn_id.as_deref() == Some(plan.turn_id.as_str())
            && self.ocean_turn_history_start == plan.history_start
            && self.transcript_identity_epoch == plan.transcript_epoch
            && self.mode == AppMode::Plan
            && !self.is_loading
            && !self.dispatch_in_flight
            && !self.remote_control.runtime_chat_blocks_local_dispatch()
            && self.queued_message_count() == 0
            && self.queued_draft.is_none()
            && self.input.is_empty()
            && self.view_stack.is_empty()
            && self.agent_focus.is_none()
    }

    /// Pop the trailing history cell, keeping revisions in sync.
    pub fn pop_history(&mut self) -> Option<HistoryCell> {
        let cell = self.history.pop();
        if cell.is_some() {
            self.history_revisions.pop();
            self.completed_assistant_outputs
                .retain(|receipt| receipt.history_index < self.history.len());
            self.context_references_by_cell.remove(&self.history.len());
            self.rebuild_session_context_references();
            self.prune_transcript_index_state(self.history.len());
            self.history_version = self.history_version.wrapping_add(1);
            self.needs_redraw = true;
        }
        cell
    }

    /// Truncate `history` (and the parallel `history_revisions` + auxiliary
    /// per-cell maps) so that only cells with index `< new_len` remain.
    /// Used by Esc-Esc backtrack (#133) to roll the visible transcript
    /// back to a chosen user message. Cells dropped here are gone — the
    /// caller is expected to also trim the matching `api_messages` so the
    /// next turn matches what the user sees.
    pub fn truncate_history_to(&mut self, new_len: usize) {
        if new_len >= self.history.len() {
            return;
        }
        self.history.truncate(new_len);
        if self.history_revisions.len() > new_len {
            self.history_revisions.truncate(new_len);
        }
        self.completed_assistant_outputs
            .retain(|receipt| receipt.history_index < new_len);
        // Drop any auxiliary maps keyed on history indices that now point
        // past the new tail. We keep the rest intact so unaffected tool
        // cells continue to render correctly.
        self.tool_cells.retain(|_, idx| *idx < new_len);
        self.tool_details_by_cell.retain(|idx, _| *idx < new_len);
        self.context_references_by_cell
            .retain(|idx, _| *idx < new_len);
        self.rebuild_session_context_references();
        self.subagent_card_index.retain(|_, idx| *idx < new_len);
        if self
            .last_fanout_card_index
            .is_some_and(|idx| idx >= new_len)
        {
            self.last_fanout_card_index = None;
        }
        self.prune_transcript_index_state(new_len);
        self.history_version = self.history_version.wrapping_add(1);
        self.needs_redraw = true;
    }

    pub(crate) fn prune_transcript_index_state(&mut self, len: usize) {
        self.transcript_identity_epoch = self.transcript_identity_epoch.wrapping_add(1);
        self.pending_thinking_translation_cells
            .retain(|_, idx| *idx < len);
        self.collapsed_cells.retain(|idx| *idx < len);
        self.submit_rewrites_by_cell.retain(|idx, _| *idx < len);
        self.cell_folds.retain(|idx, _| *idx < len);
        self.expanded_tool_runs.retain(|idx| *idx < len);
        self.turn_work_durations.retain(|idx, _| *idx < len);
        self.turn_durations_revision = self.turn_durations_revision.wrapping_add(1);
        if self.active_turn_user_index.is_some_and(|idx| idx >= len) {
            self.active_turn_user_index = None;
        }
        self.collapsed_cell_map.clear();
    }

    /// Mutable access to the shared transcript mirror. Copy-on-write: an
    /// exclusive `Arc` mutates in place, a shared one detaches first, so an
    /// outstanding engine snapshot can never observe the mutation.
    pub fn api_messages_mut(&mut self) -> &mut Vec<Message> {
        self.context_token_cache.get_mut().clear();
        Arc::make_mut(&mut self.api_messages)
    }

    /// Append a message and stamp when it landed — the persisted journal's
    /// `created_at` reads this stamp, so an entry's time is append time, not
    /// save time.
    pub fn push_api_message(&mut self, message: Message) {
        if self.api_messages.is_empty() && !self.session_journal.entries.is_empty() {
            self.window_reroot_cause
                .get_or_insert("user_turn_after_empty_path");
        }
        self.api_message_stamps
            .resize_with(self.api_messages.len(), Utc::now);
        Arc::make_mut(&mut self.api_messages).push(message);
        self.api_message_stamps.push(Utc::now());
    }

    /// Mirror an engine `SessionUpdated` projection into `api_messages`. The
    /// unchanged prefix keeps the stamps it already earned — the engine
    /// mirrors the same messages back in the same order — and only entries
    /// that are new or were rewritten (compaction) are stamped now, which
    /// lands within a turn-event of the real append. The shared snapshot is
    /// installed without copying.
    pub fn set_api_messages(&mut self, messages: Arc<Vec<Message>>) -> usize {
        let exact = self
            .api_messages
            .iter()
            .zip(messages.iter())
            .take_while(|(old, new)| old == new)
            .count();
        let unchanged = exact
            + self.api_messages[exact..]
                .iter()
                .zip(&messages[exact..])
                .take_while(|(old, new)| {
                    codewhale_models::turn_classify::same_recorded_turn(old, new)
                })
                .count();
        self.api_message_stamps
            .truncate(unchanged.min(self.api_message_stamps.len()));
        self.api_message_stamps
            .resize_with(messages.len(), Utc::now);
        self.session_turn_outcomes
            .retain(|outcome| outcome.after_message_count <= unchanged);
        if unchanged == 0 {
            match (!self.api_messages.is_empty(), !messages.is_empty()) {
                (true, true) => {
                    self.window_reroot_cause.get_or_insert("engine_projection");
                }
                (true, false) => {
                    self.window_reroot_cause
                        .get_or_insert("engine_projection_empty");
                }
                (false, true) if !self.session_journal.entries.is_empty() => {
                    self.window_reroot_cause
                        .get_or_insert("engine_projection_no_active_path");
                }
                _ => {}
            }
        }
        if unchanged == 0 || messages.len() < self.api_messages.len() {
            self.last_billed_input_tokens = None;
        }
        self.context_token_cache
            .get_mut()
            .message_tokens
            .truncate(exact);
        self.api_messages = messages;
        exact
    }

    /// Install a resumed conversation, reusing the persisted journal's
    /// per-entry `created_at` as the stamps so a next save does not rewrite
    /// history to resume time. Entries without a matching stamp fall back to
    /// now.
    pub fn restore_api_messages(
        &mut self,
        messages: Vec<Message>,
        session: &codewhale_engine::session_manager::SavedSession,
    ) {
        self.session_write_receipt = session.write_receipt.clone();
        self.session_write_owner = session
            .write_receipt
            .as_ref()
            .map(|_| codewhale_engine::session_manager::SessionWriteOwner::control());
        let journal = session.journal.clone().unwrap_or_else(|| {
            codewhale_runtime::session_tree::SessionJournal::from_messages(
                session.messages.clone(),
                session.metadata.spawn_depth,
            )
        });
        self.install_restored_api_messages(messages, journal, session.journal_message_stamps());
    }

    /// [`Self::restore_api_messages`] for a caller that owns the loaded
    /// session: the journal and the message history are *moved* out of it,
    /// not cloned, and the history goes through the owned restore projection,
    /// so a resume holds one copy of the transcript instead of three (memory
    /// note M3). `session.journal` and `session.messages` are left empty.
    pub fn restore_api_messages_from_owned(
        &mut self,
        session: &mut codewhale_engine::session_manager::SavedSession,
    ) {
        self.session_write_receipt = session.write_receipt.clone();
        self.session_write_owner = session
            .write_receipt
            .as_ref()
            .map(|_| codewhale_engine::session_manager::SessionWriteOwner::control());
        let stamps = session.journal_message_stamps();
        let journal = match session.journal.take() {
            Some(journal) => journal,
            // Legacy session without a journal: rebuild it from the saved
            // history, as the borrowing path does.
            None => codewhale_runtime::session_tree::SessionJournal::from_messages(
                session.messages.clone(),
                session.metadata.spawn_depth,
            ),
        };
        let messages = codewhale_engine::runtime_handoff::project_owned_messages_for_restore(
            std::mem::take(&mut session.messages),
        );
        self.install_restored_api_messages(messages, journal, stamps);
    }

    fn install_restored_api_messages(
        &mut self,
        messages: Vec<Message>,
        journal: codewhale_runtime::session_tree::SessionJournal,
        stamps: Vec<DateTime<Utc>>,
    ) {
        self.session_journal = journal;
        self.api_message_stamps = stamps;
        self.api_message_stamps
            .resize_with(messages.len(), Utc::now);
        self.window_reroot_cause = Some("session_restore");
        self.last_billed_input_tokens = None;
        self.context_token_cache.get_mut().clear();
        self.api_messages = Arc::new(messages);
    }

    pub fn clear_api_messages(&mut self) {
        self.session_journal = codewhale_runtime::session_tree::SessionJournal::new();
        self.api_messages_mut().clear();
        self.api_message_stamps.clear();
        self.window_reroot_cause = None;
        self.last_billed_input_tokens = None;
        self.session_turn_outcomes.clear();
        self.delegated_writes.clear();
    }

    #[must_use]
    pub fn tool_collapse_active(&self) -> bool {
        self.tool_collapse_threshold > 0 && self.tool_collapse_mode.is_active(self.calm_mode)
    }

    #[must_use]
    pub(crate) fn turn_fold_open_tail(&self) -> bool {
        self.is_loading || self.active_cell.is_some()
    }

    #[must_use]
    pub(crate) fn echoed_queued_user_count(&self) -> usize {
        self.queued_messages
            .iter()
            .filter(|message| message.history_echoed && message.extension_command.is_none())
            .count()
    }

    #[must_use]
    pub(crate) fn turn_fold_projection(&self) -> crate::tui::history::TurnFoldProjection {
        if !self.tool_collapse_active() {
            return crate::tui::history::TurnFoldProjection::default();
        }
        let active_entries = self
            .active_cell
            .as_ref()
            .map_or(&[][..], crate::tui::active_cell::ActiveCell::entries);
        let superseded_todos =
            crate::tui::history::superseded_todo_write_indices(&self.history, active_entries);
        crate::tui::history::detect_turn_folds(
            &self.history,
            active_entries,
            self.turn_fold_open_tail(),
            self.active_turn_user_index,
            self.echoed_queued_user_count(),
            &superseded_todos,
            &self.turn_work_durations,
        )
    }

    #[must_use]
    pub(crate) fn folded_turn_at(&self, index: usize) -> Option<crate::tui::history::TurnFold> {
        self.turn_fold_projection()
            .turns
            .into_iter()
            .find(|turn| turn.host() == Some(index))
            .filter(|turn| !self.expanded_tool_runs.contains(&turn.key))
    }

    #[must_use]
    pub fn tool_run_start_for_history_index(&self, index: usize) -> Option<usize> {
        if !self.tool_collapse_active() {
            return None;
        }
        let active_entries = self
            .active_cell
            .as_ref()
            .map_or(&[][..], crate::tui::active_cell::ActiveCell::entries);
        if index >= self.history.len().saturating_add(active_entries.len()) {
            return None;
        }
        let folds = self.turn_fold_projection();
        if folds.agents.contains(&index) {
            return Some(index);
        }
        let turn = folds.turn_containing(index).map(|turn| turn.key);
        if let Some(key) = turn.filter(|key| !self.expanded_tool_runs.contains(key)) {
            return Some(key);
        }
        crate::tui::history::detect_tool_runs_from_slices(
            &self.history,
            active_entries,
            self.tool_collapse_threshold,
        )
        .into_iter()
        .find(|run| index >= run.start && index < run.start.saturating_add(run.count))
        .map(|run| run.start)
        .or(turn)
    }

    #[must_use]
    pub(crate) fn transcript_fold_header_at(&self, index: usize) -> bool {
        let Some(key) = self.tool_run_start_for_history_index(index) else {
            return false;
        };
        key == index
            || self
                .turn_fold_projection()
                .turns
                .iter()
                .any(|turn| turn.key == key && turn.host() == Some(index))
    }

    pub fn toggle_tool_run_expansion_at(&mut self, index: usize) -> bool {
        let Some(start) = self.tool_run_start_for_history_index(index) else {
            return false;
        };
        if self.expanded_tool_runs.remove(&start) {
            self.show_command_result("Tool group collapsed".to_string(), StatusToastLevel::Info);
        } else {
            self.expanded_tool_runs.insert(start);
            self.show_command_result("Tool group expanded".to_string(), StatusToastLevel::Info);
        }
        self.mark_history_updated();
        true
    }

    /// Bump the active-cell revision counter and request a redraw.
    ///
    /// Use this whenever an entry inside `active_cell` is mutated. The
    /// transcript cache combines this counter with `history_version` to
    /// produce a per-cell revision so the synthetic active-cell row can be
    /// re-rendered without invalidating committed history cells.
    pub fn bump_active_cell_revision(&mut self) {
        self.active_cell_revision = self.active_cell_revision.wrapping_add(1);
        if let Some(active) = self.active_cell.as_mut() {
            active.bump_revision();
        }
        self.history_version = self.history_version.wrapping_add(1);
        self.needs_redraw = true;
    }

    /// Total number of cells in the *virtual* transcript: `history.len()`
    /// plus active cell entries (if any).
    #[must_use]
    pub fn virtual_cell_count(&self) -> usize {
        self.history.len() + self.active_cell.as_ref().map_or(0, ActiveCell::entry_count)
    }

    #[must_use]
    pub fn original_cell_index_for_rendered(&self, rendered_index: usize) -> usize {
        self.collapsed_cell_map
            .get(rendered_index)
            .copied()
            .unwrap_or(rendered_index)
    }

    /// Resolve a virtual cell index to either a committed history cell or an
    /// active-cell entry. Used by the pager / details lookup code so it can
    /// transparently address still-in-flight cells.
    #[must_use]
    pub fn cell_at_virtual_index(&self, index: usize) -> Option<&HistoryCell> {
        if index < self.history.len() {
            self.history.get(index)
        } else {
            let entry_idx = index - self.history.len();
            self.active_cell
                .as_ref()
                .and_then(|active| active.entries().get(entry_idx))
        }
    }

    /// Resolve the tool-detail record for a committed or still-active virtual
    /// transcript cell.
    #[must_use]
    pub fn tool_detail_record_for_cell(&self, index: usize) -> Option<&ToolDetailRecord> {
        if let Some(detail) = self.tool_details_by_cell.get(&index) {
            return Some(detail);
        }
        let active_entry = |tool_id: &str| {
            self.active_cell
                .as_ref()
                .and_then(|active| active.entry_index_for_tool(tool_id))
                .map(|entry| self.history.len() + entry)
        };
        self.active_tool_details.values().find(|detail| {
            self.tool_cells.get(&detail.tool_id).copied() == Some(index)
                || active_entry(&detail.tool_id) == Some(index)
        })
    }

    /// Whether a virtual transcript cell can open a meaningful `v` detail
    /// view. Thinking cells render their own raw text inline so there is no
    /// separate "raw" target. Error cells always get a full-message target so
    /// recovery instructions cannot be stranded below a short terminal view.
    #[must_use]
    pub fn cell_has_detail_target(&self, index: usize) -> bool {
        self.tool_detail_record_for_cell(index).is_some()
            || matches!(
                self.cell_at_virtual_index(index),
                Some(HistoryCell::Error { .. } | HistoryCell::Tool(_) | HistoryCell::SubAgent(_))
            )
    }

    /// Space owner: selection, newest visible cell, then latest virtual cell.
    #[must_use]
    pub(crate) fn transcript_action_owner(&self) -> Option<TranscriptActionOwner> {
        let meta = self.viewport.transcript_cache.line_meta();
        let selected = self
            .viewport
            .transcript_selection
            .ordered_endpoints()
            .and_then(|(start, _)| meta.get(start.line_index));
        let start = self.viewport.last_transcript_top.min(meta.len());
        let end = start
            .saturating_add(self.viewport.last_transcript_visible)
            .min(meta.len());
        let cell_index = selected
            .into_iter()
            .chain(meta[start..end].iter().rev())
            .find_map(|meta| {
                meta.cell_line()
                    .map(|(idx, _)| self.original_cell_index_for_rendered(idx))
                    .filter(|&idx| self.cell_at_virtual_index(idx).is_some())
            })
            .or_else(|| self.virtual_cell_count().checked_sub(1))?;
        Some(TranscriptActionOwner {
            cell_index,
            identity_epoch: self.transcript_identity_epoch,
        })
    }

    /// Pick the detail target for the current viewport. The footer hint and
    /// Alt+V both resolve through this so they agree on the target.
    #[must_use]
    pub(crate) fn transcript_owner_at_line(
        &self,
        line_index: usize,
    ) -> Option<TranscriptActionOwner> {
        let (rendered, _) = self
            .viewport
            .transcript_cache
            .line_meta()
            .get(line_index)?
            .cell_line()?;
        Some(TranscriptActionOwner {
            cell_index: self.original_cell_index_for_rendered(rendered),
            identity_epoch: self.transcript_identity_epoch,
        })
    }

    pub(crate) fn selection_owner_cell(&self) -> Option<usize> {
        let selection = &self.viewport.transcript_selection;
        selection
            .owner
            .filter(|owner| {
                selection.is_active()
                    && owner.identity_epoch == self.transcript_identity_epoch
                    && self.cell_at_virtual_index(owner.cell_index).is_some()
            })
            .map(|owner| owner.cell_index)
    }

    pub fn detail_cell_index_for_viewport(
        &self,
        top: usize,
        visible: usize,
        line_meta: &[TranscriptLineMeta],
    ) -> Option<usize> {
        let original = |meta: &TranscriptLineMeta| {
            meta.cell_line()
                .map(|(idx, _)| self.original_cell_index_for_rendered(idx))
        };
        let selected = self
            .selection_owner_cell()
            .or_else(|| {
                self.viewport
                    .transcript_selection
                    .ordered_endpoints()
                    .and_then(|(start, _)| line_meta.get(start.line_index))
                    .and_then(original)
            })
            .filter(|&idx| self.cell_has_detail_target(idx));
        let start = top.min(line_meta.len().saturating_sub(1));
        let end = start.saturating_add(visible).min(line_meta.len());
        let mut visible_cells = line_meta[start..end].iter().filter_map(original);
        // A visible error is the most urgent detail target. Prefer the newest
        // visible error over an earlier tool card so Alt+V opens the failure
        // the user is looking at, even when both occupy the viewport.
        selected
            .or_else(|| {
                visible_cells.clone().rev().find(|&idx| {
                    matches!(
                        self.cell_at_virtual_index(idx),
                        Some(HistoryCell::Error { .. })
                    )
                })
            })
            .or_else(|| visible_cells.find(|&idx| self.cell_has_detail_target(idx)))
            .or_else(|| {
                (0..self.virtual_cell_count())
                    .rev()
                    .find(|&idx| self.cell_has_detail_target(idx))
            })
    }

    pub fn record_context_references(
        &mut self,
        history_cell: usize,
        message_index: usize,
        references: Vec<ContextReference>,
    ) {
        if references.is_empty() {
            return;
        }
        let records: Vec<SessionContextReference> = references
            .into_iter()
            .map(|reference| SessionContextReference {
                message_index,
                reference,
            })
            .collect();
        self.context_references_by_cell
            .insert(history_cell, records.clone());
        self.rebuild_session_context_references();
        self.needs_redraw = true;
    }

    pub(crate) fn record_submit_rewrite(&mut self, history_cell: usize, content: &str) {
        if let Some(recorded) = codewhale_models::turn_classify::submit_rewrite_text(content) {
            self.submit_rewrites_by_cell
                .insert(history_cell, recorded.to_string());
        }
    }

    pub fn sync_context_references_from_session(
        &mut self,
        references: &[SessionContextReference],
        message_to_cell: &HashMap<usize, usize>,
    ) {
        self.context_references_by_cell.clear();
        for record in references {
            let Some(&cell_index) = message_to_cell.get(&record.message_index) else {
                continue;
            };
            self.context_references_by_cell
                .entry(cell_index)
                .or_default()
                .push(record.clone());
        }
        self.rebuild_session_context_references();
    }

    fn rebuild_session_context_references(&mut self) {
        let mut records: Vec<SessionContextReference> = self
            .context_references_by_cell
            .values()
            .flat_map(|records| records.iter().cloned())
            .collect();
        records.sort_by_key(|record| record.message_index);
        self.session_context_references = records;
    }

    /// Mutable variant of [`Self::cell_at_virtual_index`]. Bumps the
    /// appropriate revision counter (active-cell revision when targeting an
    /// in-flight entry, history version otherwise).
    /// Shift every binding that points *into the active cell* up by `added`,
    /// to keep it pointing at the same entry after `added` cells are appended
    /// to history.
    ///
    /// Bindings below `history.len()` address finalized cells and must not
    /// move. Only called when an active cell exists: with no active cell there
    /// are no virtual indices to re-base, and shifting would corrupt real ones.
    fn rebase_active_cell_bindings(&mut self, added: usize) {
        if added == 0 || self.active_cell.is_none() {
            return;
        }
        let boundary = self.history.len();
        // The same positional shift applies to presentation state. A late
        // orphan result must not inherit the active row's fold or Hide choice.
        self.cell_folds = std::mem::take(&mut self.cell_folds)
            .into_iter()
            .map(|(index, fold)| {
                (
                    if index >= boundary {
                        index.saturating_add(added)
                    } else {
                        index
                    },
                    fold,
                )
            })
            .collect();
        for indices in [&mut self.collapsed_cells, &mut self.expanded_tool_runs] {
            *indices = std::mem::take(indices)
                .into_iter()
                .map(|index| {
                    if index >= boundary {
                        index.saturating_add(added)
                    } else {
                        index
                    }
                })
                .collect();
        }
        // A pre-insertion action still names the old virtual index. Reject
        // it until the renderer establishes the owner's new position.
        let previous_epoch = self.transcript_identity_epoch;
        self.transcript_identity_epoch = self.transcript_identity_epoch.wrapping_add(1);
        if let Some(owner) = self.viewport.transcript_selection.owner.as_mut()
            && owner.identity_epoch == previous_epoch
        {
            if owner.cell_index >= boundary {
                owner.cell_index = owner.cell_index.saturating_add(added);
            }
            owner.identity_epoch = self.transcript_identity_epoch;
        }
        for index in self
            .tool_cells
            .values_mut()
            .chain(self.pending_thinking_translation_cells.values_mut())
        {
            if *index >= boundary {
                *index = index.saturating_add(added);
            }
        }
        for (cell_index, _) in self.exploring_entries.values_mut() {
            if *cell_index >= boundary {
                *cell_index = cell_index.saturating_add(added);
            }
        }
    }

    pub fn cell_at_virtual_index_mut(&mut self, index: usize) -> Option<&mut HistoryCell> {
        if index < self.history.len() {
            // Bump only the targeted cell's revision; leave every other
            // cell's cached render intact.
            self.resync_history_revisions();
            if let Some(rev) = self.history_revisions.get_mut(index) {
                let new_rev = self.next_history_revision;
                self.next_history_revision = self.next_history_revision.wrapping_add(1);
                *rev = new_rev;
            }
            self.history_version = self.history_version.wrapping_add(1);
            self.history.get_mut(index)
        } else {
            let entry_idx = index - self.history.len();
            self.active_cell_revision = self.active_cell_revision.wrapping_add(1);
            self.history_version = self.history_version.wrapping_add(1);
            self.active_cell
                .as_mut()
                .and_then(|active| active.entry_mut(entry_idx))
        }
    }

    /// Drain the active cell into history. Companion maps that reference
    /// active-cell entries by virtual index (`tool_cells`,
    /// `tool_details_by_cell`) are rewritten to point at the new history
    /// indices. Idempotent — calling this when there is no active cell is a
    /// no-op.
    ///
    /// Caller is responsible for first marking in-progress entries with the
    /// terminal status they want (e.g. via
    /// [`ActiveCell::mark_in_progress_as_interrupted`]).
    pub fn flush_active_cell(&mut self) {
        let Some(mut active) = self.active_cell.take() else {
            self.streaming_thinking_active_entry = None;
            return;
        };
        if active.is_empty() {
            self.exploring_entries.clear();
            self.active_tool_details.clear();
            self.active_tool_entry_completed_at.clear();
            self.streaming_thinking_active_entry = None;
            self.bump_active_cell_revision();
            return;
        }

        if let Some(entry_idx) = self.streaming_thinking_active_entry.take()
            && let Some(HistoryCell::Thinking { streaming, .. }) = active.entry_mut(entry_idx)
        {
            *streaming = false;
        }

        let base_index = self.history.len();
        // Completed tools are removed from `tool_cells` before the active
        // group flushes, but `ActiveCell` deliberately keeps the stable
        // tool-to-entry binding until drain. Capture that binding first so
        // sequential or parallel tools in one model turn retain distinct raw
        // detail records instead of all falling back to the first cell.
        let detail_cell_indices: HashMap<String, usize> = self
            .active_tool_details
            .keys()
            .filter_map(|tool_id| {
                active
                    .entry_index_for_tool(tool_id)
                    .map(|entry_idx| (tool_id.clone(), base_index + entry_idx))
            })
            .collect();
        let drained = active.drain();

        let mut details = std::mem::take(&mut self.active_tool_details);
        self.active_tool_entry_completed_at.clear();
        for (tool_id, detail) in details.drain() {
            let cell_index = detail_cell_indices
                .get(&tool_id)
                .copied()
                .or_else(|| self.tool_cells.get(&tool_id).copied())
                .unwrap_or(base_index);
            self.tool_details_by_cell
                .entry(cell_index)
                .or_insert(detail);
        }

        crate::tui::tool_routing::release_oldest_tool_detail_outputs(self);
        self.exploring_entries.clear();

        for cell in drained {
            let rev = self.fresh_history_revision();
            self.history.push(cell);
            self.history_revisions.push(rev);
        }
        self.history_version = self.history_version.wrapping_add(1);
        self.needs_redraw = true;
        let selection_has_range = self
            .viewport
            .transcript_selection
            .ordered_endpoints()
            .is_some_and(|(start, end)| start != end);
        if self.viewport.transcript_scroll.is_at_tail()
            && !self.viewport.transcript_selection.dragging
            && !selection_has_range
            && !self.user_scrolled_during_stream
            // While a worker's transcript owns the conversation area, its
            // pin governs the visible viewport: main-conversation activity
            // must not yank the user's read position in the focused
            // transcript (same stick-to-bottom rule as the main pane).
            && self
                .agent_focus
                .as_ref()
                .is_none_or(|focus| focus.scroll_top.is_none())
        {
            self.scroll_to_bottom();
        }
        // A foreground workflow's finish line waits for its start card to
        // leave the active group, so the transcript reads started → finished.
        self.announce_settled_workflows();
    }

    /// Mark every still-running entry in the active cell as interrupted, then
    /// flush. Convenience helper for cancellation paths.
    pub fn finalize_active_cell_as_interrupted(&mut self) {
        if let Some(active) = self.active_cell.as_mut() {
            active.mark_in_progress_as_interrupted();
        }
        // A detached workflow outlives the turn that started it, and a
        // foreground one is cancelled by the engine, which says so with its
        // own `run_cancelled`. Neither is marked here.
        self.flush_active_cell();
    }

    /// Apply one event to the run it names, creating that run's state on
    /// first sight. Runs are independent: a newer run never replaces one that
    /// is still going, so ten concurrent workflows are ten rows.
    ///
    /// Returns whether the event was applied. Only a run's start and end ask
    /// for a repaint here; progress leaves it to the caller, which paces a
    /// fan-out's event stream (#4095).
    pub fn apply_workflow_panel_event(
        &mut self,
        event_run_id: &str,
        event: crate::tui::widgets::workflow_panel::WorkflowPanelEvent,
    ) -> bool {
        use crate::tui::widgets::workflow_panel::{
            WorkflowPanel, WorkflowPanelEvent, WorkflowPanelLifecycle,
        };
        if event_run_id.trim().is_empty() {
            return false;
        }
        if let WorkflowPanelEvent::RunStarted { run_id, .. } = &event
            && run_id != event_run_id
        {
            return false;
        }

        let lifecycle = matches!(
            &event,
            WorkflowPanelEvent::RunStarted { .. }
                | WorkflowPanelEvent::RunCompleted { .. }
                | WorkflowPanelEvent::RunCancelled { .. }
        );
        // #5528: a failed run must be loud, not just a row. Capture the
        // failure before the event is consumed below; the sticky notice fires
        // once per run because the live stream and the tool-complete hydration
        // can both deliver the same terminal event.
        let run_failure = match &event {
            WorkflowPanelEvent::RunCompleted {
                status: WorkflowPanelLifecycle::Failed,
                error,
                ..
            } => Some(error.clone()),
            _ => None,
        };
        // A cancelled run stays cancelled (the panel ignores a late
        // `run_completed`), so it must not raise a failure notice either.
        let existing = self
            .workflow_runs
            .iter()
            .position(|panel| panel.run_id == event_run_id);
        let already_failed = existing.is_some_and(|index| {
            matches!(
                self.workflow_runs[index].lifecycle,
                WorkflowPanelLifecycle::Failed | WorkflowPanelLifecycle::Cancelled
            )
        });
        match (existing, &event) {
            (Some(index), _) => self.workflow_runs[index].apply_event(event),
            (
                None,
                WorkflowPanelEvent::RunStarted {
                    run_id,
                    workflow_goal,
                    workflow_id,
                    at_ms,
                    ..
                },
            ) => {
                let label = workflow_goal
                    .clone()
                    .or_else(|| workflow_id.clone())
                    .unwrap_or_else(|| "workflow".to_string());
                let mut panel = WorkflowPanel::new(run_id.clone(), label, *at_ms);
                panel.locale = self.ui_locale;
                self.push_workflow_run(panel);
            }
            (None, _) => {
                // A late event for a run this view never saw start still
                // surfaces, under its id, rather than being dropped.
                let mut panel = WorkflowPanel::new(event_run_id, event_run_id, 0);
                panel.locale = self.ui_locale;
                panel.apply_event(event);
                self.push_workflow_run(panel);
            }
        }
        if lifecycle {
            self.needs_redraw = true;
        }
        if let Some(error) = run_failure
            && !already_failed
        {
            // The same reason the workbar and the finish row show: a failed
            // agent's own cause ("Authorization failed: …") when nothing
            // succeeded, not the run's aggregate summary.
            let detail = self
                .workflow_run(event_run_id)
                .and_then(WorkflowPanel::outcome_reason)
                .or_else(|| {
                    error
                        .as_deref()
                        .map(str::trim)
                        .filter(|detail| !detail.is_empty())
                        .map(str::to_string)
                });
            let message = match detail.as_deref() {
                Some(detail) => format!(
                    "{} · {}",
                    self.tr(MessageId::WorkflowRunFailedToast),
                    bound_agent_activity_text(detail)
                ),
                None => self.tr(MessageId::WorkflowRunFailedToast).into_owned(),
            };
            self.set_sticky_status(
                message,
                StatusToastLevel::Error,
                Some(Self::STICKY_ERROR_TTL_MS),
            );
        }
        self.announce_settled_workflows();
        true
    }

    /// Most runs kept at once. Past it the oldest settled run goes first; a
    /// live run is never evicted.
    const MAX_WORKFLOW_RUNS: usize = 64;

    pub(crate) fn push_workflow_run(
        &mut self,
        panel: crate::tui::widgets::workflow_panel::WorkflowPanel,
    ) {
        self.workflow_runs.push(panel);
        while self.workflow_runs.len() > Self::MAX_WORKFLOW_RUNS {
            let Some(oldest_settled) = self
                .workflow_runs
                .iter()
                .position(|run| run.lifecycle.is_terminal() && run.finish_announced)
            else {
                break;
            };
            self.workflow_runs.remove(oldest_settled);
        }
    }

    /// The state of one run, by id.
    pub(crate) fn workflow_run(
        &self,
        run_id: &str,
    ) -> Option<&crate::tui::widgets::workflow_panel::WorkflowPanel> {
        self.workflow_runs.iter().find(|run| run.run_id == run_id)
    }

    pub(crate) fn workflow_run_mut(
        &mut self,
        run_id: &str,
    ) -> Option<&mut crate::tui::widgets::workflow_panel::WorkflowPanel> {
        self.workflow_runs
            .iter_mut()
            .find(|run| run.run_id == run_id)
    }

    /// Whether any workflow run is still going.
    pub(crate) fn workflow_run_live(&self) -> bool {
        self.workflow_runs
            .iter()
            .any(|run| run.lifecycle.is_running())
    }

    /// A new turn clears settled rows from the workbar once nothing is still
    /// running — their finish lines are already in the transcript. While any
    /// run is live the settled ones stay, so a batch reads as one batch.
    pub(crate) fn prune_settled_workflow_runs(&mut self) {
        if self.workflow_run_live() {
            return;
        }
        let before = self.workflow_runs.len();
        self.workflow_runs
            .retain(|run| !(run.lifecycle.is_terminal() && run.finish_announced));
        if self.workflow_runs.len() != before {
            self.needs_redraw = true;
        }
    }

    /// Write each settled run's finish line into the transcript, once. The
    /// line is a `workflow` card marked `transcript_line: finished`, so it
    /// reuses the card renderer and expands in Transcript mode.
    ///
    /// One row per run: when the call that started the run is already in
    /// history (its call returned, its record still says running) and the
    /// conversation has not moved past it, that card becomes the finish — the
    /// final state replaces `started` rather than stacking a second row under
    /// it. A run that settles after a later user message gets its finish at
    /// the tail, where it is seen. The card's tool-detail record is keyed
    /// separately and still holds what the model saw.
    ///
    /// While a `workflow` card is still in the active group (a foreground
    /// `run`, or a `start` whose turn has not flushed) the line waits: pushed
    /// now it would land above the card that started it. `flush_active_cell`
    /// calls back here once the card is in history.
    pub(crate) fn announce_settled_workflows(&mut self) {
        use crate::tui::history::{GenericToolCell, HistoryCell, ToolCell, ToolStatus};
        use crate::tui::widgets::workflow_panel::WorkflowPanelLifecycle;
        if !self
            .workflow_runs
            .iter()
            .any(|run| run.lifecycle.is_terminal() && !run.finish_announced)
        {
            return;
        }
        let card_in_flight = self.active_cell.as_ref().is_some_and(|active| {
            active.entries().iter().any(|cell| {
                matches!(cell, HistoryCell::Tool(ToolCell::Generic(tool)) if tool.name == "workflow")
            })
        });
        if card_in_flight {
            return;
        }
        let record_of = |tool: &GenericToolCell| {
            tool.output
                .as_deref()
                .and_then(|out| serde_json::from_str::<serde_json::Value>(out).ok())
        };
        // A foreground `run` card that returned its settled record already
        // shows the finish (history.rs); writing another would say it twice.
        let card_owns_finish = |history: &[HistoryCell], run_id: &str| {
            history.iter().rev().any(|cell| {
                let HistoryCell::Tool(ToolCell::Generic(tool)) = cell else {
                    return false;
                };
                if tool.name != "workflow" || tool.status.is_active() {
                    return false;
                }
                let Some(value) = record_of(tool) else {
                    return false;
                };
                value.get("run_id").and_then(serde_json::Value::as_str) == Some(run_id)
                    && value.get("transcript_line").is_none()
                    && matches!(
                        value.get("status").and_then(serde_json::Value::as_str),
                        Some("completed" | "succeeded" | "degraded" | "failed" | "cancelled")
                    )
            })
        };
        // The card that started this run, when it is still showing `started`
        // and still in the current exchange. The first card naming a run is
        // the one that launched it (the id does not exist before `start`); a
        // later `status` poll returns the same running shape and must not be
        // mistaken for it. Once the conversation has moved on (a user message
        // after the card), rewriting a row far up in scrollback would leave
        // nothing at the tail to say the run settled, so the finish is
        // appended instead. A card whose call is still running is left alone:
        // its result would overwrite the finish.
        let start_card = |history: &[HistoryCell], run_id: &str| {
            let first = history.iter().position(|cell| {
                let HistoryCell::Tool(ToolCell::Generic(tool)) = cell else {
                    return false;
                };
                tool.name == "workflow"
                    && record_of(tool).is_some_and(|value| {
                        value.get("run_id").and_then(serde_json::Value::as_str) == Some(run_id)
                            && value.get("transcript_line").is_none()
                    })
            })?;
            let HistoryCell::Tool(ToolCell::Generic(tool)) = &history[first] else {
                return None;
            };
            let still_started = !tool.status.is_active()
                && record_of(tool).is_some_and(|value| {
                    matches!(
                        value.get("status").and_then(serde_json::Value::as_str),
                        None | Some("running" | "pending" | "started")
                    )
                });
            let same_exchange = !history[first + 1..]
                .iter()
                .any(|cell| matches!(cell, HistoryCell::User { .. }));
            (still_started && same_exchange).then_some(first)
        };
        let mut replaced = Vec::new();
        let mut lines = Vec::new();
        for run in &mut self.workflow_runs {
            if !run.lifecycle.is_terminal() || run.finish_announced {
                continue;
            }
            run.finish_announced = true;
            // A later card (a `status` poll, a foreground `run`) that returned
            // the settled record already shows the finish; rewriting the start
            // card too would say it twice.
            if card_owns_finish(&self.history, &run.run_id) {
                continue;
            }
            let start = start_card(&self.history, &run.run_id);
            let mut output = run.to_run_json();
            output["transcript_line"] = serde_json::Value::from("finished");
            let status = match run.lifecycle {
                WorkflowPanelLifecycle::Succeeded => ToolStatus::Success,
                WorkflowPanelLifecycle::Degraded => ToolStatus::Warning,
                _ => ToolStatus::Failed,
            };
            if let Some(index) = start
                && let Some(HistoryCell::Tool(ToolCell::Generic(card))) =
                    self.history.get_mut(index)
            {
                card.status = status;
                card.output = Some(output.to_string());
                replaced.push(index);
                continue;
            }
            lines.push(HistoryCell::Tool(ToolCell::Generic(GenericToolCell {
                name: "workflow".to_string(),
                status,
                input_summary: None,
                output: Some(output.to_string()),
                prompts: None,
                spillover_path: None,
                output_summary: None,
                is_diff: false,
            })));
        }
        for index in replaced {
            self.bump_history_cell(index);
        }
        for line in lines {
            self.add_message(line);
        }
        self.needs_redraw = true;
    }

    /// How long the "press Ctrl+C again to quit" prompt stays armed before it
    /// silently expires.
    pub const QUIT_CONFIRMATION_WINDOW: Duration = Duration::from_secs(2);

    /// Arm the quit confirmation timer. The next Ctrl+C within
    /// [`Self::QUIT_CONFIRMATION_WINDOW`] should exit the app cleanly. Call this only
    /// from idle state — while a turn is in flight or a modal is open Ctrl+C
    /// retains its existing "interrupt this turn" / "close modal" semantics.
    ///
    /// A live cloud job survives the quit by design (its runner is
    /// detached), but its sandbox keeps billing until the next startup
    /// sweep reconciles it — so arming the quit prompt also surfaces that
    /// cost in the status line. Ctrl+D exits without arming and therefore
    /// without this warning.
    pub fn arm_quit(&mut self) {
        self.quit_armed_until = Some(Instant::now() + Self::QUIT_CONFIRMATION_WINDOW);
        // The armed state must be spoken, not silent: surface the localized
        // press-again hint as a typed toast with the same lifetime as the
        // confirmation window, so the user learns a second Ctrl+C exits.
        self.push_status_toast(
            self.tr(MessageId::FooterPressCtrlCAgain),
            StatusToastLevel::Info,
            Some(Self::QUIT_CONFIRMATION_WINDOW.as_millis() as u64),
        );
    }

    /// Whether the quit timer is currently armed (i.e. a prior Ctrl+C set it
    /// and it hasn't expired yet).
    pub fn quit_is_armed(&self) -> bool {
        self.quit_armed_until
            .map(|deadline| Instant::now() < deadline)
            .unwrap_or(false)
    }

    /// Clear the quit-armed timer. Call when expiry is detected on a tick or
    /// when the user takes any other action that should disarm the prompt
    /// (typing, sending a message, etc.).
    pub fn disarm_quit(&mut self) {
        if self.quit_armed_until.is_some() {
            self.quit_armed_until = None;
            self.needs_redraw = true;
        }
    }

    /// Tick called from the redraw loop. Lets time-based UI state (the
    /// quit-armed prompt) expire even when no input event is delivered.
    pub fn tick_quit_armed(&mut self) {
        if let Some(deadline) = self.quit_armed_until
            && Instant::now() >= deadline
        {
            self.quit_armed_until = None;
            self.needs_redraw = true;
        }
    }

    pub const RECEIPT_VISIBLE_DURATION: Duration = Duration::from_secs(8);

    pub fn set_receipt_text(&mut self, text: impl Into<String>) {
        self.receipt_text = Some(text.into());
        self.receipt_started_at = Some(Instant::now());
        self.needs_redraw = true;
    }

    pub fn clear_receipt(&mut self) {
        if self.receipt_text.is_some() || self.receipt_started_at.is_some() {
            self.receipt_text = None;
            self.receipt_started_at = None;
            self.needs_redraw = true;
        }
    }

    /// Tick called from the redraw loop so transient receipts leave the UI
    /// without waiting for the next keypress.
    pub fn tick_receipt(&mut self) {
        if self
            .receipt_started_at
            .is_some_and(|started| started.elapsed() > Self::RECEIPT_VISIBLE_DURATION)
        {
            self.clear_receipt();
        }
    }

    pub fn close_slash_menu(&mut self) {
        self.slash_menu_hidden = true;
        self.needs_redraw = true;
    }

    /// Ceiling on how far the ambient clock advances per sampled frame.
    /// Bursty draw schedules (fast token streams) slow the aquarium down
    /// instead of teleporting creatures across the gap.
    pub const AMBIENT_MAX_STEP_MS: u128 = 260;
    /// Gentle-motion grace before a fully idle aquarium settles still.
    pub const AMBIENT_IDLE_SETTLE_MS: u64 = 6_000;

    /// Advance and read the ambient animation clock. Every decorative
    /// position derives from this value; it moves by real elapsed time
    /// clamped to [`Self::AMBIENT_MAX_STEP_MS`] per sample, so motion stays
    /// continuous no matter how irregular the draw schedule is.
    pub fn sample_ambient_clock_ms(&mut self) -> u128 {
        let now = Instant::now();
        let step = self
            .ambient_clock_sampled_at
            .map(|last| {
                now.duration_since(last)
                    .as_millis()
                    .min(Self::AMBIENT_MAX_STEP_MS)
            })
            .unwrap_or(0);
        self.ambient_clock_sampled_at = Some(now);
        self.ambient_clock_ms = self.ambient_clock_ms.saturating_add(step);
        self.ambient_clock_ms
    }

    /// Track idleness and report whether the ambient scene has settled.
    /// `busy` is the caller's aggregation of live activity signals (running
    /// turn, live sub-agents, active durable tasks, completion exhale, user
    /// browsing). While busy the idle anchor clears; once quiet, motion gets
    /// [`Self::AMBIENT_IDLE_SETTLE_MS`] of grace and then stills.
    pub fn ambient_idle_settled(&mut self, busy: bool, now: Instant) -> bool {
        if busy {
            self.ambient_idle_since = None;
            self.ambient_life_held_ms = None;
            return false;
        }
        let since = *self.ambient_idle_since.get_or_insert(now);
        let settled =
            now.duration_since(since) >= Duration::from_millis(Self::AMBIENT_IDLE_SETTLE_MS);
        if settled {
            self.ambient_life_held_ms
                .get_or_insert(self.ambient_clock_ms);
        }
        settled
    }

    /// Resolve one motion policy for every surface that can request or paint
    /// animation. `fancy_animations = false` is a true still mode even when
    /// the separate accessibility preference is left at its default.
    #[must_use]
    pub(crate) fn motion_policy(&self) -> MotionPolicy {
        MotionPolicy::from_settings(
            self.low_motion,
            self.fancy_animations,
            self.constrained_frame_rate,
        )
    }

    /// Resolve the `[title] …` window-title prefix for the terminal title.
    ///
    /// Precedence: the session-level `/title` override wins over the `title`
    /// config default; neither configured means no prefix (the historical
    /// window titles stay byte-for-byte unchanged). This is deliberately
    /// independent of [`session_title`](Self::session_title) — the session
    /// *name* keeps identifying the composer border and picker, while this
    /// prefix only decorates the terminal window/tab title.
    #[must_use]
    pub(crate) fn window_title_prefix(&self) -> Option<&str> {
        self.window_title
            .as_deref()
            .or(self.title_default.as_deref())
            .filter(|prefix| !prefix.trim().is_empty())
    }

    /// Bridge the centralized policy into transcript renderers that still
    /// accept the legacy boolean motion contract.
    #[must_use]
    pub(crate) fn effective_low_motion_for_status(&self) -> bool {
        self.motion_policy().as_low_motion()
    }

    pub fn transcript_render_options(&self) -> TranscriptRenderOptions {
        TranscriptRenderOptions {
            superseded_work_receipt: false,
            newest_user_turn: false,
            locale: self.ui_locale,
            show_thinking: self.show_thinking,
            thinking_checkpoints: self.thinking_read_window.projection(),
            thinking_highlight: self.thinking_highlight,
            thinking_default_expanded: self.thinking_default_expanded,
            thinking_preview_lines: self.thinking_preview_lines,
            verbose: self.verbose_transcript,
            show_tool_details: self.show_tool_details,
            inline_diff_mode: self.inline_diff_mode,
            calm_mode: self.calm_mode,
            low_motion: self.effective_low_motion_for_status(),
            motion_mode: self.motion_policy().mode(),
            spacing: self.transcript_spacing,
            palette_mode: self.ui_theme.mode,
            prose_measure: self.prose_measure,
        }
    }

    /// Handle terminal resize event.
    pub fn handle_resize(&mut self, width: u16, height: u16) {
        let preserved_scroll = (!self.viewport.transcript_scroll.is_at_tail())
            .then_some(self.viewport.last_transcript_top);
        // Wrapped rows already key themselves by width and render options.
        // Height changes only affect the final reasoning preview (#6652).
        self.viewport.pending_terminal_size = Some(ratatui::layout::Size::new(width, height));

        if let Some(top) = preserved_scroll {
            self.viewport.transcript_scroll = TranscriptScroll::at_line(top);
        }

        self.viewport.pending_scroll_delta = 0;
        self.viewport.transcript_selection.clear();

        self.viewport.last_transcript_area = None;
        self.viewport.last_prompt_area = None;
        self.viewport.last_transcript_top = 0;
        // Seed visible height from the resize event so paging keys use a
        // useful page size immediately, before the next render updates it.
        self.viewport.last_transcript_visible = (height as usize).saturating_sub(2).max(1);
        self.viewport.last_transcript_total = 0;
        self.viewport.last_transcript_padding_top = 0;
        self.viewport.jump_to_latest_button_area = None;
        self.viewport.pinned_prompt_area = None;
        self.viewport.pinned_prompt_message = None;

        self.needs_redraw = true;
    }

    pub fn scroll_up(&mut self, amount: usize) {
        let delta = i32::try_from(amount).unwrap_or(i32::MAX);
        self.viewport.pending_scroll_delta =
            self.viewport.pending_scroll_delta.saturating_sub(delta);
        if self.agent_focus.is_none() {
            self.user_scrolled_during_stream = true;
        }
        self.needs_redraw = true;
    }

    pub fn scroll_down(&mut self, amount: usize) {
        let delta = i32::try_from(amount).unwrap_or(i32::MAX);
        self.viewport.pending_scroll_delta =
            self.viewport.pending_scroll_delta.saturating_add(delta);
        if self.agent_focus.is_none() {
            self.user_scrolled_during_stream = true;
        }
        self.needs_redraw = true;
    }

    pub fn scroll_to_bottom(&mut self) {
        self.viewport.pending_scroll_delta = 0;
        self.viewport.jump_to_latest_button_area = None;
        // While a worker's transcript owns the conversation area, the
        // jump-to-bottom affordances (Ctrl+End, Alt+G, the jump-to-latest
        // button, sending a follow-up) must release its pin too: the two
        // surfaces share one command set, so returning to the live tail has
        // to mean the tail the user is actually looking at.
        if let Some(focus) = self.agent_focus.as_mut() {
            focus.scroll_top = None;
        } else {
            self.viewport.transcript_scroll = TranscriptScroll::to_bottom();
            self.user_scrolled_during_stream = false;
        }
        self.needs_redraw = true;
    }

    /// Jump the transcript viewport so rendered line `line` becomes its top
    /// row. The pinned prompt header calls this to return to the user message
    /// it names. Mirrors the wheel/scrollbar path: pending wheel deltas are
    /// dropped so the jump lands where it was asked to, and the viewport
    /// leaves the live tail.
    pub fn scroll_to_transcript_line(&mut self, line: usize) {
        self.viewport.transcript_scroll = TranscriptScroll::at_line(line);
        self.viewport.pending_scroll_delta = 0;
        // `at_line` is never the tail sentinel, so this reads as `true` today;
        // keep the same expression the scrollbar-jump path uses so the two
        // stay in step if `at_line` ever clamps to tail on its own.
        self.user_scrolled_during_stream = !self.viewport.transcript_scroll.is_at_tail();
        self.needs_redraw = true;
    }

    /// First rendered line of the user message named by the pinned prompt
    /// header, resolved against the current transcript layout.
    ///
    /// The header records the message, not a line offset, and this resolves
    /// that identity at click time — a rewrite between paint and click then
    /// cannot land the jump on a stale offset. Returns `None` when the
    /// message is no longer rendered (collapsed or filtered out), so a stale
    /// click cannot teleport the viewport.
    pub fn pinned_prompt_target_line(&self) -> Option<usize> {
        let message = self.viewport.pinned_prompt_message?;
        let map = &self.collapsed_cell_map;
        self.viewport
            .transcript_cache
            .line_meta()
            .iter()
            .enumerate()
            .find_map(|(line_index, meta)| {
                let TranscriptLineMeta::CellLine {
                    cell_index,
                    line_in_cell: 0,
                    ..
                } = meta
                else {
                    return None;
                };
                let original = map.get(*cell_index).copied().unwrap_or(*cell_index);
                (original == message).then_some(line_index)
            })
    }

    pub(crate) fn follow_up_queue_full(&self) -> bool {
        self.queued_messages.len() + self.preparing_steers.len() >= MAX_QUEUED_MESSAGES
    }

    pub fn queue_message(&mut self, message: QueuedMessage) {
        if message.extension_command.is_some() {
            self.restore_unsent_message(message);
            return;
        }
        if self.follow_up_queue_full() {
            self.restore_unsent_message(message);
            let notice = self
                .tr(MessageId::QueueFullNotice)
                .replace("{max}", &MAX_QUEUED_MESSAGES.to_string());
            self.push_status_toast(notice, StatusToastLevel::Warning, None);
            return;
        }
        self.queued_messages.push_back(message);
    }

    pub fn pop_queued_message(&mut self) -> Option<QueuedMessage> {
        if self.held_restored_queue > 0 {
            return None;
        }
        self.remove_queued_message(0)
    }

    pub(crate) fn settle_queue_after_turn(
        &mut self,
        status: codewhale_engine::core::events::TurnOutcomeStatus,
    ) -> Option<QueuedMessage> {
        if status == codewhale_engine::core::events::TurnOutcomeStatus::Completed {
            self.pop_queued_message()
        } else {
            self.held_restored_queue = self.queued_messages.len();
            if self.queued_draft.is_some() {
                self.queued_draft_was_held = true;
            }
            None
        }
    }

    pub fn remove_queued_message(&mut self, index: usize) -> Option<QueuedMessage> {
        let message = self.take_queued_message_for_dispatch(index)?;
        let mut removed_index = index;
        for pending in self.preparing_steers.iter_mut().rev() {
            removed_index = pending.forget_queue_position(removed_index);
        }
        Some(message)
    }

    pub(crate) fn clear_visible_queued_messages(&mut self) {
        while let Some(index) = self.queued_messages.len().checked_sub(1) {
            self.remove_queued_message(index);
        }
    }

    pub(crate) fn take_queued_message_for_dispatch(
        &mut self,
        index: usize,
    ) -> Option<QueuedMessage> {
        let message = self.queued_messages.remove(index)?;
        if index < self.held_restored_queue {
            self.held_restored_queue -= 1;
        }
        Some(message)
    }

    pub fn queued_message_count(&self) -> usize {
        self.queued_messages.len()
    }

    /// Pop the most-recently queued message back into the composer for editing
    /// (issue #85 — ↑ affordance). The popped message is parked in
    /// [`Self::queued_draft`] so the next Enter re-queues it carrying its
    /// original skill instruction. No-op if the composer already has typed
    /// content or a draft is already being edited — surfacing the affordance
    /// would be ambiguous in either case.
    ///
    /// Returns `true` when the composer state was mutated.
    pub fn pop_last_queued_into_draft(&mut self) -> bool {
        let Some(last) = self.queued_messages.len().checked_sub(1) else {
            return false;
        };
        self.pop_queued_into_draft(last)
    }

    /// Same as [`Self::pop_last_queued_into_draft`] for the oldest held
    /// message, so a backlog stays in the order it was typed.
    pub fn pop_first_queued_into_draft(&mut self) -> bool {
        self.pop_queued_into_draft(0)
    }

    fn pop_queued_into_draft(&mut self, index: usize) -> bool {
        if !self.input.is_empty() || self.queued_draft.is_some() {
            return false;
        }
        let was_held = index < self.held_restored_queue;
        let Some(msg) = self.remove_queued_message(index) else {
            return false;
        };
        self.held_restored_queue = self.held_restored_queue.min(self.queued_messages.len());
        self.input = msg.display.clone();
        self.cursor_position = char_count(&self.input);
        self.selected_attachment_index = None;
        self.queued_draft = Some(msg);
        self.queued_draft_was_held = was_held;
        self.needs_redraw = true;
        true
    }

    /// Stop editing a queued follow-up and return it to the held or live queue.
    pub fn cancel_queued_draft_edit(&mut self) -> bool {
        let Some(draft) = self.queued_draft.take() else {
            return false;
        };
        let was_held = std::mem::take(&mut self.queued_draft_was_held);
        if was_held {
            let insert_index = self.held_restored_queue.min(self.queued_messages.len());
            self.queued_messages.insert(insert_index, draft);
            self.held_restored_queue = insert_index + 1;
            let mut shifted_index = insert_index;
            for pending in self.preparing_steers.iter_mut().rev() {
                shifted_index = pending.shift_for_queue_insert(shifted_index);
            }
        } else {
            self.queued_messages.push_back(draft);
        }
        self.clear_input_recoverable();
        self.needs_redraw = true;
        true
    }

    /// Decide how to route a fresh non-empty composer submit.
    ///
    /// Running turns always queue bare-Enter submissions. Ctrl+Enter is the
    /// single explicit gesture for amending the active turn, regardless of
    /// whether the provider has emitted its first token yet.
    ///
    /// Truth table:
    ///   offline=F, busy=F → Immediate
    ///   offline=F, busy=T, streaming=* → Queue (Ctrl+Enter steers)
    ///   offline=T, busy=* → Queue
    #[must_use]
    pub fn decide_submit_disposition(&self) -> SubmitDisposition {
        if self.offline_mode {
            return SubmitDisposition::Queue;
        }
        // A spawned dispatch is still resolving route/sending the op (#4605);
        // queue rather than spawn a second dispatch that could reorder ops.
        if self.dispatch_in_flight {
            return SubmitDisposition::Queue;
        }
        if !self.is_loading {
            return SubmitDisposition::Immediate;
        }
        // Busy: queue the message. Steer is an explicit Ctrl+Enter gesture,
        // not a timing-sensitive change in bare Enter behavior.
        SubmitDisposition::Queue
    }

    /// Resolve Enter-shaped input from the same state used by composer hints.
    ///
    /// Bare Enter is portable across supported terminals: it sends while idle,
    /// queues while busy, and an empty Enter sends the oldest queued message
    /// now, into the active turn or as a new one. Ctrl+Enter remains accepted
    /// when a terminal can report it distinctly, but is intentionally not
    /// advertised because many terminals encode it exactly like Enter.
    #[must_use]
    pub fn decide_composer_submit(&self, chord: ComposerSubmitChord) -> ComposerSubmitAction {
        if self.input.is_empty() {
            if !self.offline_mode && self.queued_draft.is_none() && !self.queued_messages.is_empty()
            {
                return ComposerSubmitAction::SendQueuedNow;
            }
            return ComposerSubmitAction::Noop;
        }

        let disposition = match chord {
            ComposerSubmitChord::Enter => self.decide_submit_disposition(),
            ComposerSubmitChord::CtrlEnter
                if self.is_loading && !self.offline_mode && !self.dispatch_in_flight =>
            {
                SubmitDisposition::Steer
            }
            ComposerSubmitChord::CtrlEnter => self.decide_submit_disposition(),
        };
        ComposerSubmitAction::Submit(disposition)
    }

    /// Mark the in-flight streaming Assistant cell as interrupted: prepend
    /// `[interrupted]` to whatever streamed so far (so the user can see what
    /// was salvaged) and flip `streaming` off so the spinner halts. No-op if
    /// no Assistant cell is currently streaming.
    ///
    /// Deliberate divergence from openai/codex which discards partial output
    /// on abort — V4 thinking is expensive and the user usually wants to see
    /// what the model produced before steering.
    pub fn finalize_streaming_assistant_as_interrupted(&mut self) {
        let Some(index) = self.streaming_message_index.take() else {
            return;
        };
        if let Some(HistoryCell::Assistant { content, streaming }) = self.history.get_mut(index) {
            *streaming = false;
            if content.is_empty() {
                *content = "[interrupted]".to_string();
            } else if !content.starts_with("[interrupted]") {
                content.insert_str(0, "[interrupted] ");
            }
        }
        self.bump_history_cell(index);
    }

    /// Retry a `try_lock` up to `retries` times, yielding the thread between
    /// attempts. Returns `Some(guard)` on success, `None` if the lock
    /// remains contended after all retries. Reached from the async UI/event
    /// paths, so this must not park a Tokio worker with `thread::sleep` —
    /// `yield_now` covers the microsecond-scale critical sections behind
    /// these mutexes, and a still-contended lock degrades to `None`.
    fn retry_lock<T>(
        mutex: &tokio::sync::Mutex<T>,
        retries: u32,
    ) -> Option<tokio::sync::MutexGuard<'_, T>> {
        for _ in 0..retries {
            if let Ok(guard) = mutex.try_lock() {
                return Some(guard);
            }
            std::thread::yield_now();
        }
        None
    }

    /// Capture the durable Work state without ever converting lock contention
    /// into an empty snapshot.
    pub fn work_state_snapshot(&self) -> Result<Option<SessionWorkState>, String> {
        if let Some(work) = self.runtime_services.work.as_ref() {
            return work
                .capture(self.current_session_id.as_deref())
                .map(|state| {
                    state.map(|state| SessionWorkState {
                        graph: Some(state.graph),
                        todos: state.todos,
                        plan: state.plan,
                    })
                });
        }
        let todos = Self::retry_lock(&self.todos, 100)
            .ok_or_else(|| "To-do state is busy; try saving again".to_string())?;
        let plan = Self::retry_lock(&self.plan_state, 100)
            .ok_or_else(|| "Plan state is busy; try saving again".to_string())?;
        let state = SessionWorkState {
            graph: None,
            todos: todos.snapshot(),
            plan: plan.snapshot(),
        };
        Ok((!state.is_empty()).then_some(state))
    }

    /// Non-blocking snapshot for the render/event loop. Automatic persistence
    /// must skip a contended first save instead of pausing the UI or writing a
    /// false empty state.
    pub fn try_work_state_snapshot(&mut self) -> Result<Option<SessionWorkState>, String> {
        if let Some(work) = self.runtime_services.work.as_ref() {
            let state = work
                .try_capture(self.current_session_id.as_deref())
                .map(|state| {
                    state.map(|state| SessionWorkState {
                        graph: Some(state.graph),
                        todos: state.todos,
                        plan: state.plan,
                    })
                })?;
            self.last_known_work_state = Some(state.clone());
            return Ok(state);
        }
        let todos = self
            .todos
            .try_lock()
            .map_err(|_| "To-do state is busy".to_string())?;
        let plan = self
            .plan_state
            .try_lock()
            .map_err(|_| "Plan state is busy".to_string())?;
        let state = SessionWorkState {
            graph: None,
            todos: todos.snapshot(),
            plan: plan.snapshot(),
        };
        let state = (!state.is_empty()).then_some(state);
        drop(plan);
        drop(todos);
        self.last_known_work_state = Some(state.clone());
        Ok(state)
    }

    /// Atomically replace the live Work state from a saved session.
    pub fn restore_work_state(
        &mut self,
        session_id: &str,
        workspace: &Path,
        state: Option<&SessionWorkState>,
    ) -> Result<(), String> {
        if let Some(work) = self.runtime_services.work.as_ref() {
            let empty = SessionWorkState::default();
            let state = state.unwrap_or(&empty);
            let restored = work.restore_with_workspace_owner_bindings(
                session_id,
                workspace,
                state.graph.as_ref(),
                &state.todos,
                &state.plan,
            )?;
            let normalized_state = restored.map(|state| SessionWorkState {
                graph: Some(state.graph),
                todos: state.todos,
                plan: state.plan,
            });
            self.work_surface.record_restored_session(
                session_id,
                normalized_state
                    .as_ref()
                    .and_then(|state| state.graph.as_ref()),
            );
            self.last_known_work_state = Some(normalized_state);
            return Ok(());
        }
        let (restored_todos, restored_plan) = match state {
            Some(state) => (
                TodoList::from_snapshot(&state.todos)?,
                PlanState::from_snapshot(&state.plan),
            ),
            None => (TodoList::new(), PlanState::default()),
        };
        let normalized_state = SessionWorkState {
            graph: None,
            todos: restored_todos.snapshot(),
            plan: restored_plan.snapshot(),
        };

        let mut todos = Self::retry_lock(&self.todos, 100)
            .ok_or_else(|| "To-do state is busy; session was not restored".to_string())?;
        let mut plan = Self::retry_lock(&self.plan_state, 100)
            .ok_or_else(|| "Plan state is busy; session was not restored".to_string())?;
        *todos = restored_todos;
        *plan = restored_plan;
        drop(plan);
        drop(todos);
        self.work_surface.record_restored_session(session_id, None);
        self.last_known_work_state =
            Some((!normalized_state.is_empty()).then_some(normalized_state));
        Ok(())
    }

    pub fn clear_todos(&mut self) -> bool {
        if let Some(work) = self.runtime_services.work.as_ref() {
            if !work.clear(self.current_session_id.as_deref()) {
                return false;
            }
            self.last_known_work_state = Some(None);
            return true;
        }
        // Acquire both stores before mutating either one. `/clear` must never
        // report success after clearing only half of the Work surface.
        let Some(mut todos) = Self::retry_lock(&self.todos, 100) else {
            return false;
        };
        let Some(mut plan) = Self::retry_lock(&self.plan_state, 100) else {
            return false;
        };
        todos.clear();
        *plan = PlanState::default();
        drop(plan);
        drop(todos);
        self.last_known_work_state = Some(None);
        true
    }

    pub fn publish_saved_work_state(
        &mut self,
        owner: Option<&str>,
        state: Option<&SessionWorkState>,
    ) -> Result<WorkProjectionPublish, String> {
        let Some(work) = self.runtime_services.work.as_ref() else {
            self.retire_work_projection_pending();
            return Ok(WorkProjectionPublish::Unchanged);
        };
        let published = work
            .publish_pending_sync_matching(owner, state.and_then(|state| state.graph.as_ref()))?;
        if published {
            self.retire_work_projection_pending();
            return Ok(WorkProjectionPublish::Published);
        }
        if work.has_pending_publish() {
            return Ok(WorkProjectionPublish::PendingNewerUpdate);
        }
        self.retire_work_projection_pending();
        Ok(WorkProjectionPublish::Unchanged)
    }

    pub fn update_model_compaction_budget(&mut self) {
        let (provider, model, limits, window) = self.effective_budget_route();
        let model = model.to_string();
        self.compact_threshold =
            codewhale_engine::route_budget::compaction_threshold_for_route_at_percent_with_window(
                provider,
                &model,
                limits,
                window.map(|window| window.tokens),
                self.auto_compact_threshold_percent,
            );
        if !self.auto_compact_user_configured {
            self.auto_compact = codewhale_engine::route_budget::auto_compact_default_for_route(
                provider, &model, limits,
            );
        }
    }

    pub fn set_active_route_limits(&mut self, limits: RouteLimits) {
        self.active_route_limits = codewhale_engine::route_budget::known_route_limits(limits);
    }

    /// Install an already-resolved runtime route receipt in one operation so
    /// endpoint-sensitive reasoning and context reporting cannot drift apart.
    pub fn set_active_route_resolution(
        &mut self,
        base_url: impl Into<String>,
        limits: RouteLimits,
        context_window: codewhale_engine::route_runtime::ContextWindowResolution,
    ) {
        self.active_route_base_url = base_url.into();
        self.set_active_route_limits(limits);
        self.active_context_window_source = context_window.source;
        self.active_context_window = Some(context_window);
    }

    /// Refresh the operator-configured windows for the active provider
    /// identity: the provider-level default plus its per-model table (#6108).
    pub fn set_active_context_window_override(
        &mut self,
        config: &codewhale_runtime::config::Config,
        identity: &codewhale_runtime::config::ProviderIdentity,
    ) {
        self.active_context_window_override = config.context_window_for_provider_config(identity);
        self.active_model_context_windows = config.model_context_windows_for(identity).cloned();
        self.active_context_window = self.configured_context_window_for(&self.model.clone());
        if let Some(resolution) = self.active_context_window {
            self.active_context_window_source = resolution.source;
        }
        if self.active_route_limits.is_none() {
            self.active_route_limits = self.context_window_override_limits();
        }
    }

    /// Effective operator-configured window for an exact wire model id on the
    /// active provider: a `model_context_windows` hit wins over the provider
    /// default (#6108). `None` when the operator configured neither rung.
    pub(crate) fn configured_context_window_for(
        &self,
        model: &str,
    ) -> Option<codewhale_engine::route_runtime::ContextWindowResolution> {
        self.active_model_context_windows
            .as_ref()
            .and_then(|table| table.get(model).copied())
            .filter(|window| *window > 0)
            .map(
                |tokens| codewhale_engine::route_runtime::ContextWindowResolution {
                    tokens,
                    source: codewhale_engine::route_runtime::ContextWindowSource::ConfiguredModel,
                },
            )
            .or_else(|| {
                self.active_context_window_override
                    .filter(|window| *window > 0)
                    .map(
                        |tokens| codewhale_engine::route_runtime::ContextWindowResolution {
                            tokens,
                            source:
                                codewhale_engine::route_runtime::ContextWindowSource::Configured,
                        },
                    )
            })
    }

    pub fn context_window_override_limits(&self) -> Option<RouteLimits> {
        self.configured_context_window_for(&self.model)
            .map(|resolution| RouteLimits {
                context_tokens: Some(u64::from(resolution.tokens)),
                ..RouteLimits::default()
            })
    }

    pub(crate) fn refresh_model_settings(&mut self, config: &Config) {
        self.configured_models = config.custom_models.clone().unwrap_or_default();
        self.literal_auto_providers = config
            .provider_identities()
            .into_iter()
            .filter(|identity| config.literal_auto_for(identity))
            .map(|identity| identity.key.to_string())
            .collect();
    }

    pub(crate) fn uses_literal_auto(&self) -> bool {
        self.literal_auto_providers
            .contains(self.provider_identity_for_persistence())
    }

    pub fn set_model_selection(&mut self, model: String) {
        let auto_model = !self.uses_literal_auto() && model.trim().eq_ignore_ascii_case("auto");
        let model_changed = self.model != model || self.auto_model != auto_model;
        self.model = if auto_model {
            "auto".to_string()
        } else {
            model
        };
        self.auto_model = auto_model;
        if model_changed {
            self.active_route_limits = self.context_window_override_limits();
            self.active_context_window = self.configured_context_window_for(&self.model);
            self.active_context_window_source = self.active_context_window.map_or_else(
                || {
                    codewhale_engine::route_runtime::resolve_context_window(
                        self.api_provider,
                        &self.model,
                        self.active_route_limits,
                        None,
                        None,
                    )
                    .source
                },
                |window| window.source,
            );
        }
        self.last_effective_model = None;
        self.last_effective_budget = None;
        self.last_effective_provider = None;
        self.last_effective_provider_identity = None;
        self.last_auto_route_receipt = None;
        self.pending_auto_route_receipt = None;
        self.last_effective_reasoning_effort = None;
        // Auto model routing is independent from an explicitly requested raw
        // reasoning tier. Never reuse the route-normalized live value here:
        // fixed DeepSeek can collapse low→high and Codex off→low.
        if auto_model {
            self.reasoning_effort = self
                .reasoning_effort_preference
                .unwrap_or(ReasoningEffort::Auto);
        } else {
            let requested = self
                .reasoning_effort_preference
                .unwrap_or(self.reasoning_effort);
            self.reasoning_effort = requested.normalize_for_provider(self.api_provider);
        }
    }

    pub fn model_selection_for_persistence(&self) -> String {
        if self.auto_model
            || (!self.uses_literal_auto() && self.model.trim().eq_ignore_ascii_case("auto"))
        {
            "auto".to_string()
        } else {
            self.model.clone()
        }
    }

    /// Atomic latest Auto route metadata for session snapshots. The provider,
    /// exact identity, model, and receipt are either persisted together or
    /// omitted together so a resumed session cannot display a mixed route.
    #[must_use]
    pub(crate) fn auto_route_for_persistence(
        &self,
    ) -> Option<codewhale_engine::session_manager::SavedAutoRouteReceipt> {
        if !self.auto_model {
            return None;
        }
        let (provider, model, receipt) = (
            self.last_effective_provider?,
            self.last_effective_model.as_ref()?,
            self.last_auto_route_receipt.as_ref()?,
        );
        if model.trim().is_empty() {
            return None;
        }
        let provider_identity = self
            .last_effective_provider_identity
            .clone()
            .unwrap_or_else(|| {
                if provider == ProviderKind::Custom {
                    self.provider_identity_for_persistence().to_string()
                } else {
                    provider.as_str().to_string()
                }
            });
        Some(codewhale_engine::session_manager::SavedAutoRouteReceipt {
            provider,
            provider_identity,
            model: model.clone(),
            receipt: receipt.clone(),
            effective_reasoning_effort: self.last_effective_reasoning_effort.map(Into::into),
            context_window: self.matching_auto_budget().map(|budget| budget.window),
        })
    }

    #[must_use]
    pub(crate) fn provider_identity_for_persistence(&self) -> &str {
        self.provider_identity
            .as_ref()
            .map_or("unavailable", |identity| identity.key.as_str())
    }

    #[must_use]
    pub(crate) fn provider_id_for_persistence(&self) -> Option<&str> {
        self.provider_identity
            .as_ref()
            .and_then(codewhale_runtime::config::ProviderIdentity::persisted_id)
    }

    #[cfg(test)]
    pub(crate) fn set_provider_identity(
        &mut self,
        provider: ProviderKind,
        identity: impl Into<String>,
    ) {
        let key: String = identity.into();
        // This fixture helper has no parsed Config proof for an absent ID.
        // Legacy-root tests must install their actually captured record instead.
        self.set_provider_identity_record(
            codewhale_runtime::config::ProviderIdentity::test_exact_identity(provider, key),
        );
    }

    pub(crate) fn set_provider_identity_record(
        &mut self,
        identity: codewhale_runtime::config::ProviderIdentity,
    ) {
        self.api_provider = identity.provider;
        self.provider_identity = Some(identity);
    }

    pub(crate) fn admitted_provider_identity(
        &self,
    ) -> Result<&codewhale_runtime::config::ProviderIdentity, String> {
        self.provider_identity.as_ref().filter(|identity| identity.provider == self.api_provider)
            .ok_or_else(|| "The active provider route was not admitted; repair its configuration before running a request.".to_string())
    }

    pub fn accepts_custom_model_ids(&self) -> bool {
        self.model_ids_passthrough
            || codewhale_config::descriptors::provider_passes_model_through(self.api_provider)
    }

    pub(crate) fn apply_provider_switch_reasoning_effort(
        &mut self,
        provider: ProviderKind,
        base_url: &str,
        model_override: Option<&str>,
    ) {
        let wire_model = model_override.unwrap_or(&self.model);
        let inferred = model_override.and_then(|model| {
            codewhale_runtime::config::legacy_deepseek_alias_effort_for_route(
                provider, base_url, model,
            )
        });
        self.reasoning_effort = if let Some(requested) = self.reasoning_effort_preference {
            requested.normalize_for_route_identity(
                provider,
                self.provider_identity_for_persistence(),
                base_url,
                wire_model,
            )
        } else if let Some(effort) = inferred {
            ReasoningEffort::from_setting(effort)
                .normalize_for_route(provider, base_url, wire_model)
        } else if let Some(default) =
            ReasoningEffort::catalog_default(provider, base_url, wire_model)
        {
            default
        } else {
            self.reasoning_effort.normalize_for_route_identity(
                provider,
                self.provider_identity_for_persistence(),
                base_url,
                wire_model,
            )
        };
        self.invalidate_route_receipts_for_reasoning_change();
    }

    pub fn effective_model_for_budget(&self) -> &str {
        if self.auto_model {
            return self
                .matching_auto_budget()
                .filter(|budget| !budget.restored)
                .map_or(DEFAULT_TEXT_MODEL, |budget| budget.model.as_str());
        }
        &self.model
    }

    pub(crate) fn effective_context_window(&self) -> u32 {
        let (provider, model, limits, window) = self.effective_budget_route();
        window.map_or_else(
            || codewhale_engine::route_budget::route_context_window_tokens(provider, model, limits),
            |window| window.tokens,
        )
    }

    pub(crate) fn matching_auto_budget(&self) -> Option<&AutoRouteBudget> {
        self.last_effective_budget.as_ref().filter(|budget| {
            self.auto_model
                && self.last_effective_provider == Some(budget.provider)
                && self.last_effective_provider_identity.as_deref()
                    == Some(&budget.provider_identity)
                && self.last_effective_model.as_deref() == Some(&budget.model)
        })
    }

    pub(crate) fn effective_budget_route(
        &self,
    ) -> (
        ProviderKind,
        &str,
        Option<RouteLimits>,
        Option<codewhale_engine::route_runtime::ContextWindowResolution>,
    ) {
        if let Some(budget) = self.matching_auto_budget()
            && !budget.restored
        {
            return (
                budget.provider,
                &budget.model,
                budget.limits,
                Some(budget.window),
            );
        }
        (
            self.api_provider,
            self.effective_model_for_budget(),
            self.active_route_limits,
            self.active_context_window,
        )
    }

    pub(crate) fn effective_context_window_source(
        &self,
    ) -> codewhale_engine::route_runtime::ContextWindowSource {
        self.effective_budget_route()
            .3
            .map_or(self.active_context_window_source, |window| window.source)
    }

    pub fn model_display_label(&self) -> String {
        if let Some(session) = self.external_agent.as_ref() {
            return session.agent_name.clone();
        }
        if self.auto_model {
            if let Some(effective) = self.last_effective_model.as_deref()
                && effective != "auto"
            {
                return format!("auto: {effective}");
            }
            return "auto".to_string();
        }
        self.model.clone()
    }

    /// Provider/model identity used by the in-flight or most recent request.
    /// This is the display contract for auto routing and must match billing.
    #[must_use]
    pub fn effective_route_display(&self) -> (ProviderKind, String) {
        if let Some((provider, model, _)) = self.pending_turn_route.as_ref() {
            return (*provider, model.clone());
        }
        if self.auto_model
            && let (Some(provider), Some(model)) = (
                self.last_effective_provider,
                self.last_effective_model.as_ref(),
            )
        {
            return (provider, model.clone());
        }
        (self.api_provider, self.model_display_label())
    }

    /// Exact non-secret route label for user-visible status surfaces.
    #[must_use]
    pub fn effective_route_identity_display(&self) -> (String, String) {
        if let Some(session) = self.external_agent.as_ref() {
            return ("ACP".to_string(), session.agent_name.clone());
        }
        let (provider, model) = self.effective_route_display();
        let identity = if provider == ProviderKind::Custom {
            if self.pending_turn_route.is_none() && self.auto_model {
                self.last_effective_provider_identity
                    .as_deref()
                    .unwrap_or_else(|| self.provider_identity_for_persistence())
            } else {
                self.provider_identity_for_persistence()
            }
        } else {
            provider.provider().display_name()
        };
        (identity.to_string(), model)
    }

    fn effective_reasoning_effort_for_active_route(
        &self,
        requested: ReasoningEffort,
    ) -> EffectiveReasoningEffort {
        let route_truth = self.active_reasoning_route_truth();
        let auto_route_has_receipt = self
            .active_turn
            .as_ref()
            .and_then(|turn| turn.route.as_ref())
            .is_some_and(|route| route.receipt.is_some());
        if self.auto_model
            && !auto_route_has_receipt
            && self.last_auto_route_receipt.is_some()
            && requested == self.reasoning_effort
            && let Some(effective) = self.last_effective_reasoning_effort
        {
            // Once a concrete Auto route has been accepted, its normalized
            // tier remains the display authority until the model or requested
            // effort changes. The configured classifier route is not evidence
            // of what the completed turn received.
            return effective;
        }
        if requested == self.reasoning_effort
            && requested == ReasoningEffort::Auto
            && let Some(effective) = self.last_effective_reasoning_effort
        {
            // The accepted route receipt is already the strongest available
            // truth. Preserve enabled-but-untiered and unavailable states
            // instead of forcing them through the tier-only projection.
            return effective;
        }
        let effective = if requested == ReasoningEffort::Auto {
            ReasoningEffort::Auto
        } else if self.auto_model && !auto_route_has_receipt {
            // The configured provider is only the classifier's starting
            // point, not the route that will receive the request.
            requested
        } else if let Some((provider, _, base_url, model)) = route_truth {
            requested.normalize_for_route(provider, base_url, model)
        } else {
            requested.normalize_for_route(
                self.api_provider,
                &self.active_route_base_url,
                &self.model,
            )
        };

        // Prefer the immutable installed-client receipt while a turn is live.
        // If it is unavailable, only use the configured route when no pending
        // or active foreign route could make that identity stale.
        if let Some((provider, _, base_url, model)) = route_truth {
            if let Some(constrained) =
                codewhale_engine::work_graph::constrained_effective_reasoning_for_route(
                    requested.into(),
                    provider,
                    base_url,
                    model,
                )
            {
                return constrained.into();
            }
        } else if self.active_turn.as_ref().is_some_and(|turn| {
            turn.route.as_ref().is_some_and(|route| {
                matches!(
                    route.provider,
                    ProviderKind::Zai
                        | ProviderKind::Minimax
                        | ProviderKind::MinimaxAnthropic
                        | ProviderKind::Custom
                ) && route.receipt.is_none()
            })
        }) || self
            .pending_turn_route
            .as_ref()
            .is_some_and(|(provider, _, _)| {
                matches!(
                    provider,
                    ProviderKind::Zai
                        | ProviderKind::Minimax
                        | ProviderKind::MinimaxAnthropic
                        | ProviderKind::Custom
                )
            })
        {
            // A route without its immutable endpoint receipt cannot prove
            // first-party semantics from provider/model identity alone.
            return EffectiveReasoningEffort::Unavailable;
        }
        EffectiveReasoningEffort::Tier(effective)
    }

    fn active_reasoning_route_truth(&self) -> Option<(ProviderKind, &str, &str, &str)> {
        if let Some(route) = self
            .active_turn
            .as_ref()
            .and_then(|turn| turn.route.as_ref())
        {
            route.receipt.as_ref().map(|receipt| {
                (
                    receipt.provider(),
                    receipt.provider_identity(),
                    receipt.endpoint_identity(),
                    receipt.wire_model(),
                )
            })
        } else if self.pending_turn_route.is_none() {
            Some((
                self.api_provider,
                self.provider_identity_for_persistence(),
                self.active_route_base_url.as_str(),
                self.model.as_str(),
            ))
        } else {
            None
        }
    }

    fn reasoning_effort_resolution_label(
        requested: ReasoningEffort,
        effective: EffectiveReasoningEffort,
        provider: ProviderKind,
    ) -> String {
        match effective {
            EffectiveReasoningEffort::Tier(effective) => {
                if requested == effective {
                    return effective.display_label_for_provider(provider).to_string();
                }
                let effective = effective.display_label_for_provider(provider);
                format!("{}→{effective}", requested.short_label())
            }
            EffectiveReasoningEffort::ThinkingEnabledGranularityUnavailable => format!(
                "{}→thinking enabled; granularity unavailable",
                requested.short_label()
            ),
            EffectiveReasoningEffort::Unavailable => {
                format!("{}→effective unavailable", requested.short_label())
            }
        }
    }

    pub fn reasoning_effort_display_label(&self) -> String {
        let requested = self.reasoning_effort;
        let effective = self.effective_reasoning_effort_for_active_route(requested);
        Self::reasoning_effort_resolution_label(requested, effective, self.api_provider)
    }

    /// The effort label the metrics line's route segment may state: the
    /// resolution label when the route can prove an effective tier (or an
    /// enabled-but-untiered toggle), `None` when it cannot (#5950). A custom
    /// OpenAI-compatible route with no endpoint receipt is the usual `None`;
    /// printing `high→effective unavailable` there was a placeholder that
    /// could never resolve, so the row omits the field instead. `/status`
    /// and the effort cycle message still state the unavailable case in
    /// full via [`Self::reasoning_effort_display_label`].
    #[must_use]
    pub(crate) fn provable_reasoning_effort_label(&self) -> Option<String> {
        if self.external_agent.is_some() {
            return None;
        }
        (self.effective_reasoning_effort_for_active_route(self.reasoning_effort)
            != EffectiveReasoningEffort::Unavailable)
            .then(|| self.reasoning_effort_display_label())
    }

    /// Return the concrete provider/model route whose current prompt may be
    /// inspected or replayed.
    ///
    /// For a fixed selection, the active route is authoritative. For Auto,
    /// `self.model` is only the selector sentinel, so the latest completed
    /// turn supplies provider/model/endpoint truth. A restored Auto session
    /// retains provider/model but not a raw endpoint; warmup may re-resolve
    /// that route from live config, while inspect fails honestly until a new
    /// turn captures the endpoint.
    #[must_use]
    pub(crate) fn cache_replay_target(&self) -> Option<CacheReplayTarget> {
        if !self.auto_model {
            let model = self.model.trim();
            if model.is_empty() || (!self.uses_literal_auto() && model.eq_ignore_ascii_case("auto"))
            {
                return None;
            }
            let base_url = (!self.active_route_base_url.trim().is_empty())
                .then(|| self.active_route_base_url.clone());
            return Some(CacheReplayTarget {
                provider: self.api_provider,
                provider_identity: self.provider_identity_for_persistence().to_string(),
                provider_id: self.provider_id_for_persistence().map(str::to_string),
                model: model.to_string(),
                base_url,
            });
        }

        let provider = self.last_effective_provider?;
        let model = self.last_effective_model.as_deref()?.trim();
        if model.is_empty() || model.eq_ignore_ascii_case("auto") {
            return None;
        }
        let provider_identity = self
            .last_effective_provider_identity
            .as_deref()
            .map(str::trim)
            .filter(|identity| !identity.is_empty())
            .map(str::to_string)
            .or_else(|| {
                (provider != ProviderKind::Custom).then(|| provider.as_str().to_string())
            })?;
        let provider_id = if provider != ProviderKind::Custom {
            Some(provider.as_str().to_string())
        } else if !provider_identity.eq_ignore_ascii_case(ProviderKind::Custom.as_str()) {
            Some(provider_identity.clone())
        } else if self.api_provider == ProviderKind::Custom
            && self
                .provider_identity_for_persistence()
                .eq_ignore_ascii_case(&provider_identity)
        {
            self.provider_id_for_persistence().map(str::to_string)
        } else {
            None
        };

        let latest_matches_route = self
            .session
            .turn_cache_history
            .back()
            .is_some_and(|record| {
                record.auto_model
                    && record.provider == Some(provider)
                    && record
                        .model
                        .as_deref()
                        .is_some_and(|record_model| record_model.eq_ignore_ascii_case(model))
                    && record
                        .provider_identity
                        .as_deref()
                        .map(str::trim)
                        .filter(|identity| !identity.is_empty())
                        .map_or(provider != ProviderKind::Custom, |identity| {
                            identity == provider_identity
                        })
            });
        let warmup_base_url = self
            .session
            .last_warmup_key
            .as_ref()
            .filter(|key| {
                key.provider == provider_identity
                    && key.model.eq_ignore_ascii_case(model)
                    && !key.base_url.trim().is_empty()
            })
            .map(|key| key.base_url.clone());
        let base_url = latest_matches_route
            .then(|| self.session.last_base_url.clone())
            .flatten()
            .or(warmup_base_url)
            .filter(|base_url| !base_url.trim().is_empty());

        Some(CacheReplayTarget {
            provider,
            provider_identity,
            provider_id,
            model: model.to_string(),
            base_url,
        })
    }

    /// Provider-facing effort used when replaying the current prompt for cache
    /// inspection or warmup on one exact route.
    #[must_use]
    pub(crate) fn reasoning_effort_api_value_for_replay(
        &self,
        provider: ProviderKind,
        identity: &str,
        base_url: &str,
        model: &str,
    ) -> Option<&'static str> {
        let requested = if self.reasoning_effort == ReasoningEffort::Auto {
            self.last_effective_reasoning_effort?
                .request_tier_for_replay()?
        } else {
            self.reasoning_effort
        };
        requested
            .normalize_for_route_identity(provider, identity, base_url, model)
            .api_value_for_provider(provider)
    }

    pub fn compaction_config(&self) -> CompactionConfig {
        let (provider, model, limits, window) = self.effective_budget_route();
        let mut config = self.compaction_config_for_route(provider, model, limits, window);
        // These cached fields are the active-route compatibility authority and
        // are updated together by `update_model_compaction_budget`. Commands
        // and embedders may also adjust them directly between route updates.
        config.enabled = self.auto_compact;
        config.token_threshold = self.compact_threshold;
        config
    }

    /// Build compaction policy from one already-resolved provider route.
    ///
    /// Auto routing can select a provider/model whose context limits differ
    /// from the route currently displayed by the app. Callers dispatching that
    /// turn must derive every compaction input from the selected descriptor,
    /// not from the previous route cached in `App`.
    pub(crate) fn compaction_config_for_route(
        &self,
        provider: ProviderKind,
        model: &str,
        route_limits: Option<RouteLimits>,
        context_window: Option<codewhale_engine::route_runtime::ContextWindowResolution>,
    ) -> CompactionConfig {
        CompactionConfig {
            enabled: if self.auto_compact_user_configured {
                self.auto_compact
            } else {
                codewhale_engine::route_budget::auto_compact_default_for_route(provider, model, route_limits)
            },
            token_threshold:
                codewhale_engine::route_budget::compaction_threshold_for_route_at_percent_with_window(
                    provider,
                    model,
                    route_limits,
                    context_window.map(|window| window.tokens),
                    self.auto_compact_threshold_percent,
                ),
            model: model.to_string(),
            effective_context_window: Some(context_window.map_or_else(
                || codewhale_engine::route_budget::route_context_window_tokens(provider, model, route_limits),
                |window| window.tokens,
            )),
            summary_instructions: self.compaction_summary_instructions.clone(),
            retained_user_message_tokens: self.compaction_retained_user_message_tokens,
            ..Default::default()
        }
    }

    pub fn fallback_chain_entries(&self) -> Vec<(usize, ProviderKind, bool)> {
        let Some(chain) = &self.provider_chain else {
            return Vec::new();
        };
        let position = chain.position();
        chain
            .providers()
            .iter()
            .enumerate()
            .map(|(index, provider)| (index, *provider, index == position))
            .collect()
    }

    pub fn fallback_chain_position(&self) -> Option<usize> {
        self.provider_chain.as_ref().map(ProviderChain::position)
    }

    pub fn fallback_chain_len(&self) -> usize {
        self.provider_chain
            .as_ref()
            .map_or(0, |chain| chain.providers().len())
    }

    /// Whether a fallback chain entry can serve a turn right now (#2574).
    ///
    /// Mirrors the provider picker's eligibility: hosted providers need a key
    /// (`has_api_key_for`, captured into `provider_readiness` at startup) while
    /// self-hosted providers (Ollama/vLLM/SGLang) are always ready. Providers
    /// absent from the captured identity snapshot remain unready; a display
    /// kind cannot establish credentials for a missing or custom route.
    fn fallback_provider_is_ready(&self, provider: ProviderKind) -> bool {
        self.provider_readiness
            .iter()
            .find_map(|(candidate, ready)| {
                (candidate.provider == provider && candidate.key.as_str() == provider.as_str())
                    .then_some(*ready)
            })
            .unwrap_or(false)
    }

    /// Advance to the next *eligible* provider in the fallback chain (#2574).
    ///
    /// Walks the chain from the current position, skipping entries that are not
    /// ready (hosted providers missing auth) and recording a clear note for each
    /// skip. Local providers are always eligible. Returns the first ready
    /// provider, or `None` (with an exhaustion reason) when every remaining entry
    /// is unready or the end of the chain is reached. `ProviderChain::advance`
    /// stays pure — the readiness filtering lives here at the App level.
    ///
    /// Note: auth-rejection (401) failures never reach this path; the caller
    /// excludes them from fallback so a bad key does not silently rotate
    /// providers (see `apply_engine_error_to_app`).
    ///
    /// Local/private policy (#2574): when the chain's primary provider is a
    /// self-hosted / local runtime, cloud candidates are skipped with a clear
    /// note so a local/private route never silently falls back out to a hosted
    /// provider. Self-hosted siblings remain eligible. The policy is anchored
    /// to the original primary; a cloud primary may still hop through a local
    /// runtime and then back to another cloud fallback.
    pub fn advance_fallback(&mut self, reason: impl Into<String>) -> Option<ProviderKind> {
        let reason = reason.into();
        self.provider_chain.as_ref()?;

        let origin_is_local = self
            .provider_chain
            .as_ref()
            .and_then(|chain| chain.providers().first().copied())
            .is_some_and(|kind| {
                kind.provider().credential_help().acquisition
                    == codewhale_config::provider::CredentialAcquisition::LocalOptional
            });

        let mut skip_notes: Vec<String> = Vec::new();
        let mut chosen: Option<ProviderKind> = None;
        while let Some(next_kind) = self
            .provider_chain
            .as_mut()
            .and_then(ProviderChain::advance)
        {
            let candidate = next_kind;
            if origin_is_local
                && candidate.provider().credential_help().acquisition
                    != codewhale_config::provider::CredentialAcquisition::LocalOptional
            {
                skip_notes.push(format!(
                    "skipped {}: local/private policy (no local->cloud fallback)",
                    candidate.as_str()
                ));
                continue;
            }
            if self.fallback_provider_is_ready(candidate) {
                chosen = Some(candidate);
                break;
            }
            skip_notes.push(format!("skipped {}: needs auth", candidate.as_str()));
        }

        let skipped = if skip_notes.is_empty() {
            String::new()
        } else {
            format!(" ({})", skip_notes.join("; "))
        };

        let Some(next_provider) = chosen else {
            let total = self
                .provider_chain
                .as_ref()
                .map_or(0, |chain| chain.providers().len());
            self.last_fallback_reason = Some(format!(
                "Fallback chain exhausted after {total} provider(s): {reason}{skipped}"
            ));
            return None;
        };

        let identity = self
            .provider_readiness
            .iter()
            .find(|(identity, ready)| {
                *ready
                    && identity.provider == next_provider
                    && identity.key.as_str() == next_provider.as_str()
            })?
            .0
            .clone();
        self.set_provider_identity_record(identity);
        self.last_fallback_reason = Some(format!(
            "Fell back to {} after recoverable provider error: {reason}{skipped}",
            next_provider.as_str()
        ));
        Some(next_provider)
    }

    pub fn is_fallback_active(&self) -> bool {
        self.provider_chain
            .as_ref()
            .is_some_and(ProviderChain::is_fallback_active)
    }
}

fn active_agent_approved_plugin_names(registry: &codewhale_plugins::PluginRegistry) -> Vec<String> {
    registry
        .list()
        .iter()
        .filter(|plugin| {
            plugin.active()
                && matches!(
                    plugin.approved_by,
                    Some(codewhale_plugins::host_services::PluginApprover::Agent(_))
                )
        })
        .map(|plugin| {
            crate::commands::groups::plugins::render::escape_review_text(
                plugin.name(),
                crate::commands::groups::plugins::render::ReviewTextContext::Plain,
            )
        })
        .collect()
}

pub fn media_attachment_reference(kind: &str, path: &Path, description: Option<&str>) -> String {
    match description {
        Some(description) if !description.trim().is_empty() => {
            format!(
                "[Attached {kind}: {} at {}]",
                description.trim(),
                path.display()
            )
        }
        _ => format!("[Attached {kind}: {}]", path.display()),
    }
}

#[cfg(test)]
mod tests;

#[cfg(test)]
impl App {
    pub(crate) fn capture_session_fixture_source(&mut self) {
        use codewhale_engine::session_manager::{SessionManager, SessionWriteOwner};
        let Some(id) = self.current_session_id.as_deref() else {
            return;
        };
        let manager = SessionManager::default_location().expect("fixture session manager");
        let source = match manager.load_session_snapshot(id) {
            Ok(session) => session.write_receipt,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                match manager
                    .load_session_checkpoint(id)
                    .expect("fixture checkpoint source")
                {
                    Some(session) => session.write_receipt,
                    None => Some(
                        manager
                            .expect_absent_session(id)
                            .expect("fresh fixture source"),
                    ),
                }
            }
            Err(error) => panic!("fixture session source: {error}"),
        };
        self.session_write_receipt = Some(source.expect("fixture admitted source"));
        self.session_write_owner = Some(SessionWriteOwner::control());
    }
}
