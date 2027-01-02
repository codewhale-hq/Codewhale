//! Plain data types shared across the TUI: modes, effort/collapse/display
//! enums, the public `TuiOptions` construction bag, queued-message records,
//! and the action enums drained by the event loop.
//!
//! Everything here is pure data (plus parsing/labeling helpers that need no
//! `App` state). The TUI-owned items are re-exported from `app.rs` so existing
//! `crate::tui::app::X` paths are unchanged; types owned by another crate
//! (such as [`AppMode`]) are named at their own crate path instead.

use super::*;

use codewhale_config::AppMode;

/// What an interactive setting selection actually did.
///
/// The three cases are genuinely different to the user, and the boolean this
/// replaced conflated the last two: a refused selection and an accepted one
/// that only wrote the startup default both returned `false`, so every caller
/// reported "already in that mode" and showed no receipt for the write.
///
/// Only [`Self::Changed`] means live session state moved — that is the case
/// that must still emit an `AppAction` so the engine is resynchronized.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SettingSelection {
    /// Live state moved, and the startup default was persisted.
    Changed,
    /// Live state already matched, and the startup default was persisted. This
    /// is the normal shape after a session restore, where the live value and
    /// the startup default legitimately disagree.
    PersistedSame,
    /// Refused by the turn lock or the Work receipt store.
    Refused,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct DialStep {
    pub mode_changed: bool,
    pub posture_changed: bool,
}

impl DialStep {
    #[must_use]
    pub fn changed(self) -> bool {
        self.mode_changed || self.posture_changed
    }
}

impl SettingSelection {
    /// Whether live state moved — i.e. whether the engine needs resyncing.
    #[must_use]
    pub fn changed_live_state(self) -> bool {
        matches!(self, Self::Changed)
    }

    /// Whether the selection was accepted at all (either case that persisted).
    #[must_use]
    #[cfg(test)]
    pub fn accepted(self) -> bool {
        !matches!(self, Self::Refused)
    }
}

/// Localized, TUI-only presentation of [`AppMode`]. Kept out of
/// codewhale-config so the mode type does not depend on the locale packs.
pub trait AppModeUi {
    /// Localized short name for the mode picker (user-facing surface only).
    fn display_name_localized(self, locale: Locale) -> Cow<'static, str>;
    /// Localized one-line hint for the mode picker (user-facing surface only).
    fn picker_hint_localized(self, locale: Locale) -> Cow<'static, str>;
}

impl AppModeUi for AppMode {
    /// Localized short name for the mode picker (user-facing surface only).
    fn display_name_localized(self, locale: Locale) -> Cow<'static, str> {
        tr(
            locale,
            match self {
                AppMode::Agent => MessageId::AppModeAgent,
                AppMode::Plan => MessageId::AppModePlan,
            },
        )
    }

    /// Localized one-line hint for the mode picker (user-facing surface only).
    fn picker_hint_localized(self, locale: Locale) -> Cow<'static, str> {
        tr(
            locale,
            match self {
                AppMode::Agent => MessageId::AppModeAgentHint,
                AppMode::Plan => MessageId::AppModePlanHint,
            },
        )
    }
}

/// Exact provider/model route whose prompt can be inspected or replayed.
///
/// Auto-model sessions keep `model == "auto"` as the user's selection, so
/// cache operations must carry the last concrete route separately. The base
/// URL is absent after restoring an older session because saved Auto receipts
/// intentionally do not persist raw endpoints.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct CacheReplayTarget {
    pub(crate) provider: ProviderKind,
    pub(crate) provider_identity: String,
    /// Additive exact provider id used by persisted-route resolution.
    /// `None` is meaningful for the legacy root-level `custom` route.
    pub(crate) provider_id: Option<String>,
    pub(crate) model: String,
    pub(crate) base_url: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ComposerDensity {
    Compact,
    Comfortable,
    Spacious,
}

impl ComposerDensity {
    #[must_use]
    pub fn from_setting(value: &str) -> Self {
        match value.trim().to_ascii_lowercase().as_str() {
            "compact" | "tight" => Self::Compact,
            "spacious" | "loose" => Self::Spacious,
            _ => Self::Comfortable,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TranscriptSpacing {
    Compact,
    Spacious,
}

impl TranscriptSpacing {
    #[must_use]
    pub fn from_setting(value: &str) -> Self {
        match value.trim().to_ascii_lowercase().as_str() {
            "compact" | "tight" => Self::Compact,
            _ => Self::Spacious,
        }
    }
}

/// Controls how dense tool-call runs are collapsed in the transcript.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ToolCollapseMode {
    /// Collapse qualifying tool runs by default.
    ///
    /// Collapsed success cells keep the tool-name + arg/command summary as the
    /// single intent line (#3256 decision): that is already the model-visible
    /// call summary, so a second "intent" source is not required.
    Compact,
    /// Never collapse tool runs automatically.
    Expanded,
    /// Collapse only when calm mode is active.
    Calm,
}

impl ToolCollapseMode {
    #[must_use]
    pub fn from_setting(value: &str) -> Self {
        match value.trim().to_ascii_lowercase().as_str() {
            "expanded" | "off" | "none" => Self::Expanded,
            "calm" | "calm-mode" | "calm_only" | "calm-only" => Self::Calm,
            // `collapsed`/`collapse` are issue #3256's preferred names for the
            // default; treat them like the canonical `compact`.
            _ => Self::Compact,
        }
    }

    #[must_use]
    pub fn as_setting(self) -> &'static str {
        match self {
            Self::Compact => "compact",
            Self::Expanded => "expanded",
            Self::Calm => "calm",
        }
    }

    #[must_use]
    pub fn is_active(self, calm_mode: bool) -> bool {
        match self {
            Self::Compact => true,
            Self::Expanded => false,
            Self::Calm => calm_mode,
        }
    }
}

/// Configuration required to bootstrap the TUI.
#[derive(Clone)]
#[allow(clippy::struct_excessive_bools)]
pub struct TuiOptions {
    pub model: String,
    pub workspace: PathBuf,
    pub config_path: Option<PathBuf>,
    pub config_profile: Option<String>,
    pub allow_shell: bool,
    pub use_mouse_capture: bool,
    /// Enable terminal bracketed-paste mode (OSC `?2004h` / `?2004l`). Defaults
    /// on; settable via `bracketed_paste = false` in `settings.toml` for the
    /// rare terminal that mishandles it.
    pub use_bracketed_paste: bool,
    /// Maximum number of concurrent sub-agents.
    pub max_subagents: usize,
    pub skills_dir: PathBuf,
    pub memory_path: PathBuf,
    pub mcp_config_path: PathBuf,
    pub use_memory: bool,
    /// Start in agent mode (defaults to agent; --yolo starts in YOLO)
    pub start_in_agent_mode: bool,
    /// Skip onboarding screens
    pub skip_onboarding: bool,
    /// Auto-approve tool executions (yolo mode)
    pub yolo: bool,
    /// Resume a previous session by ID
    pub resume_session_id: Option<String>,
    /// Startup input: a prompt to submit, or remote control to begin.
    pub initial_input: Option<InitialInput>,
    /// One-line receipt to show once at startup.
    ///
    /// Auto-resume uses this to say what it did — reattached, or fell back to
    /// a fresh transcript because the candidate was missing, unreadable, or
    /// recorded against a different workspace (#2934). Silence is the correct
    /// value when nothing happened worth reporting.
    pub startup_notice: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum InitialInput {
    /// Pre-populate the composer, submit it once startup is ready, then keep
    /// the interactive session open for follow-up messages (#2370).
    Submit(String),
    /// Begin account-owned web remote control after the TUI is initialized.
    RemoteControl,
}

// === Sub-state structs for App field organization (#377) ===

/// Vim modal editing mode for the composer input area.
///
/// Enabled via `[composer] mode = "vim"` in `settings.toml`.  When the
/// composer vim mode is active the user starts in `Normal` mode and presses
/// `i`, `a`, or `o` to enter `Insert` mode.  `Esc` from `Insert` returns to
/// `Normal`.  Standard vim motions (`h`/`j`/`k`/`l`, `w`/`b`, `0`/`$`, `x`,
/// `dd`) work in `Normal` mode.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum VimMode {
    /// Normal / command mode — motions and operators, no text insertion.
    #[default]
    Normal,
    /// Insert mode — characters are appended at the cursor as typed.
    Insert,
}

impl VimMode {}

/// Message queued while the engine is busy.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct QueuedMessage {
    pub display: String,
    pub skill_instruction: Option<String>,
    pub fleet_coordination: bool,
    pub fleet_mission: Option<u64>,
    pub skill_provenance: Option<codewhale_skills::SkillProvenance>,
    pub extension_command: Option<(
        codewhale_engine::extension_host::command::ExtensionCommandRef,
        String,
    )>,
    pub approved_plan: Option<String>,
    pub owner_input: bool,
    /// True once this turn has been painted into `history` as `HistoryCell::User`.
    /// Queue/offline submit echoes before the model runs; Immediate prepare skips
    /// a second paint when this is set so drained queued turns do not double.
    pub history_echoed: bool,
    pub waiting_for_relay: bool,
    pub submit_rewrite: Option<SubmitRewrite>,
}

#[derive(Clone, PartialEq, Eq)]
pub struct SubmitRewrite {
    pub original: String,
    pub owner_input: bool,
}

impl std::fmt::Debug for SubmitRewrite {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("SubmitRewrite")
            .field("original", &"<redacted>")
            .field("owner_input", &self.owner_input)
            .finish()
    }
}

/// The message the current turn was dispatched with, and the transcript cell
/// that shows it. When the engine reports the turn was never sent (a key
/// rejected before any model output), this is what goes back in the composer,
/// skill included, and the bubble that comes out of the transcript (#6566).
#[derive(Debug, Clone)]
pub struct UnansweredSubmission {
    pub message: QueuedMessage,
    pub history_cell: usize,
}

/// A steer handed to the engine that the engine has not yet recorded.
///
/// Live-only, and deliberately not in `api_messages`: `EngineHandle::steer`
/// succeeding means the channel took the text, not that a turn accepted it.
/// The engine commits a steer at a step boundary and drops one whose turn has
/// already moved on, so painting a settled transcript cell at send time
/// produced a cell that could sit above the work it followed, or survive
/// forever for a steer the model never saw (#6190). It becomes a real cell
/// when the engine's own record shows it, and a "could not send" receipt when
/// the turn ends without it.
#[derive(Debug, Clone)]
pub struct InflightSteer {
    /// The composed message, carried so acceptance can paint the same cell
    /// (including the queue-time echo it may already own).
    pub message: QueuedMessage,
    /// Exactly what was handed to `EngineHandle::steer`. The engine records
    /// this as the first text block of the accepted user message, which is
    /// what acceptance matches on.
    pub content: String,
    /// `api_messages.len()` when the steer was sent — the lower bound for the
    /// acceptance search, so an identical earlier message cannot claim it.
    pub sent_after_index: usize,
    /// Held until acceptance knows the message index to anchor them to.
    pub references: Vec<codewhale_core::ContextReference>,
}

/// How a freshly-typed user input should be sent.
///
/// Picked by [`App::decide_composer_submit`] when the user submits a
/// non-empty composer.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SubmitDisposition {
    /// Engine idle and online: send immediately.
    Immediate,
    /// Park on `queued_messages` (offline, or engine busy — #382).
    Queue,
    /// Amend the active turn immediately (#382).
    Steer,
}

/// Enter-shaped gestures understood by the composer state machine.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ComposerSubmitChord {
    Enter,
    CtrlEnter,
}

/// The complete result of resolving a submit gesture against composer state.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ComposerSubmitAction {
    Submit(SubmitDisposition),
    /// Send the oldest queued message now: into the active turn while one
    /// runs, otherwise as a new turn.
    SendQueuedNow,
    Noop,
}

/// Detailed tool payload attached to a history cell.
#[derive(Debug, Clone)]
pub struct ToolDetailRecord {
    pub tool_id: String,
    pub tool_name: String,
    pub input: Value,
    pub output: Option<String>,
}

/// Lightweight task view for sidebar rendering.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TaskPanelEntry {
    pub id: String,
    pub status: String,
    pub prompt_summary: String,
    pub duration_ms: Option<u64>,
    pub kind: TaskPanelEntryKind,
    pub stale: bool,
    pub elapsed_since_output_ms: Option<u64>,
    pub owner_agent_id: Option<String>,
    pub owner_agent_name: Option<String>,
    /// #2889: structured current activity for the Work panel.
    pub current_tool: Option<String>,
    pub role: Option<String>,
    pub files_touched: u32,
    /// A finished shell's exit code. `None` while running, and for durable
    /// tasks.
    pub exit_code: Option<i64>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TaskPanelEntryKind {
    Background,
    Shell,
}

impl QueuedMessage {
    pub fn new(display: String, skill_instruction: Option<String>) -> Self {
        Self {
            display,
            skill_instruction,
            fleet_coordination: false,
            fleet_mission: None,
            skill_provenance: None,
            extension_command: None,
            approved_plan: None,
            owner_input: true,
            history_echoed: false,
            waiting_for_relay: false,
            submit_rewrite: None,
        }
    }

    #[must_use]
    pub(crate) fn fleet_turn(&self) -> codewhale_engine::core::engine::handle::FleetTurn {
        codewhale_engine::core::engine::handle::FleetTurn {
            enabled: self.fleet_coordination,
            mission: self.fleet_mission.unwrap_or(0),
        }
    }

    #[must_use]
    pub fn authored_text(&self) -> &str {
        self.submit_rewrite
            .as_ref()
            .map_or(self.display.as_str(), |rewrite| rewrite.original.as_str())
    }

    pub fn apply_submit_rewrite(&mut self, replacement: String) {
        let original = std::mem::replace(&mut self.display, replacement);
        let owner_input = std::mem::replace(&mut self.owner_input, false);
        if self.submit_rewrite.is_none() {
            self.submit_rewrite = Some(SubmitRewrite {
                original,
                owner_input,
            });
        }
    }

    #[must_use]
    pub(crate) fn into_authored(mut self) -> Self {
        if let Some(rewrite) = self.submit_rewrite.take() {
            self.display = rewrite.original;
            self.owner_input = rewrite.owner_input;
        }
        self
    }

    #[must_use]
    pub fn with_approved_plan(mut self, approved_plan: Option<String>) -> Self {
        self.approved_plan = approved_plan;
        if self.approved_plan.is_some() {
            self.owner_input = false;
        }
        self
    }

    #[must_use]
    pub fn without_owner_input(mut self) -> Self {
        self.owner_input = false;
        self
    }

    #[must_use]
    pub fn with_skill_provenance(
        mut self,
        provenance: Option<codewhale_skills::SkillProvenance>,
    ) -> Self {
        self.skill_provenance = provenance;
        self
    }

    #[must_use]
    pub(crate) fn is_workflow_draft(&self) -> bool {
        self.skill_instruction
            .as_deref()
            .is_some_and(|instruction| {
                instruction.starts_with(
                    codewhale_command_contract::workflow::WORKFLOW_DRAFT_INSTRUCTION_PREFIX,
                )
            })
    }

    #[cfg(test)]
    pub fn content(&self) -> String {
        if let Some(skill_instruction) = self.skill_instruction.as_ref() {
            format!(
                "{skill_instruction}\n\n---\n\nUser request: {}",
                self.display
            )
        } else {
            self.display.clone()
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

// === Actions ===

/// A typed goal-control request accepted by the TUI and delivered to the
/// engine mailbox. Keeping this separate from transcript text lets the host
/// persist, retry, and reconcile controls without impersonating the user.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum GoalControlIntent {
    SetStatus {
        status: codewhale_engine::tools::goal::GoalStatus,
        clear: bool,
    },
    SetObjective {
        objective: String,
        token_budget: Option<u32>,
    },
}

/// One accepted goal control waiting for its authoritative GoalUpdated
/// receipt. `dispatched` distinguishes mailbox backpressure from an operation
/// already ordered in the engine channel; both remain pending until receipt.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct PendingGoalControl {
    pub goal_id: Option<String>,
    pub intent: GoalControlIntent,
    pub dispatched: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ComputerUseRequest {
    On,
    Off,
    Update,
}

#[derive(Debug, Clone)]
pub enum ComputerUseAction {
    Download {
        previous: Option<String>,
    },
    Install {
        previous: Option<String>,
        download: Result<std::sync::Arc<codewhale_plugins::install::PreparedRemote>, String>,
    },
    Approve {
        expected: String,
    },
}

/// Actions emitted by the UI event loop.
#[derive(Debug, Clone, PartialEq)]
pub enum AppAction {
    OpenUndoSelector,
    UndoLatestRequest {
        force: bool,
    },
    SetWorkspaceTrust {
        trusted: bool,
        save: bool,
    },
    Quit,
    LoadSession(PathBuf),
    RemoteControl(codewhale_app_server::remote_control::RemoteControlAction),
    NewSession {
        sync: codewhale_command_contract::facets::SessionSyncPayload,
        force: bool,
        draft: Option<String>,
        role_id: Option<String>,
    },
    SyncSession {
        session_id: Option<String>,
        messages: Vec<Message>,
        system_prompt: Option<SystemPrompt>,
        model: String,
        workspace: PathBuf,
        mode: AppMode,
        agent_preset: Option<String>,
    },
    SetConversationMode {
        id: String,
    },
    /// `None` reports the current role; `Some(id)` installs one, and is refused
    /// once the conversation has its first turn.
    SetSessionRole {
        role_id: Option<String>,
    },
    OpenConfigView,
    /// Open this workspace's `.codewhale/hooks.toml` in `$EDITOR`, creating
    /// it from a commented template first when it does not exist yet.
    EditProjectHooks,
    /// Open the native git worktree manager.
    OpenWorktreeManager,
    OpenFolderPicker,
    OpenAgentBoard,
    OpenAgentView,
    OpenPlanArtifact {
        arg: Option<String>,
    },
    /// Open the `/model` two-pane picker (Pro/Flash + Off/High/Max).
    OpenModelPicker,
    /// Open the `/provider` picker modal — DeepSeek / NVIDIA NIM / OpenRouter
    /// / Novita with inline API-key prompt for un-configured providers (#52).
    OpenSearchProviderPicker(String),
    OpenProviderPicker,
    OpenProviderKeys,
    /// Open the `/provider` picker in setup/catalog mode, optionally focused on
    /// a built-in provider that needs credentials before first use.
    OpenProviderSetup {
        provider: Option<codewhale_config::ProviderId>,
    },
    /// Open the named, keyless DS4 local-runtime preset for review and save.
    OpenDs4Setup,
    /// Run the xAI/Grok device-code flow with the TUI temporarily suspended.
    StartXaiDeviceLogin,
    OpenModelConnectionSetup,
    StartAccountConnect,
    StartAccountLogin,
    StartAccountLogout,
    /// Run native ChatGPT PKCE sign-in with the TUI temporarily suspended.
    StartChatgptPkceLogin,
    StartChatgptRevoke,
    StartPluginLogin {
        provider: String,
    },
    StartPluginLogout {
        provider: String,
    },
    /// Clear the saved OrcaRouter credential.
    StartOrcarouterRevoke,
    /// Open the `/mode` picker modal for Act / Plan / Operate.
    OpenModePicker,
    /// Refresh the engine prompt after the UI operating mode changes.
    ModeChanged(AppMode),
    /// Synchronize a saved top-level approval policy into the live Config,
    /// then refresh the engine prompt from the App's updated permission mode.
    ApprovalPolicyPersisted {
        policy: Option<String>,
    },
    /// Reload the active user permission rules after `/permissions` safely
    /// removes one from the sibling `permissions.toml`.
    PermissionRulesChanged,
    ApproveAutoReviewRetry {
        target: String,
    },
    /// Rebuild the engine's Skill/MCP catalogue from the App's newly replaced
    /// immutable plugin snapshot after trust, enable, revoke, or reload.
    PluginRegistryChanged,
    ComputerUse(ComputerUseRequest),
    /// Open the `/statusline` multi-select picker for footer items.
    OpenStatusPicker,
    /// Open the `/feedback` picker for GitHub issue/security destinations.
    OpenFeedbackPicker,
    /// Read/review a scoped immutable issue draft without parking the UI.
    ReviewIssueReport {
        id: String,
        change: Option<String>,
    },
    /// Open the `/theme` picker modal with live preview of every preset.
    OpenThemePicker,
    /// Open the `/skills manage` manager — audit inventory + owned mutations.
    OpenSkillsManager,
    /// Open the `/workflows` run dashboard — live and retained workflow runs.
    OpenWorkflowsManager,
    /// Open the unified, read-only extensions inventory on a specific tab.
    OpenExtensions {
        tab: crate::tui::views::extensions::ExtensionsTab,
    },
    CoordinateFleet(Option<String>),
    EndFleetCoordination,
    BuildFleetPreview(String),
    ReviewFleetMission(codewhale_command_contract::fleet_lane::FleetReview),
    FleetHistory(codewhale_command_contract::fleet_lane::FleetHistory),
    ReopenFleetPreview,
    OpenFleetMissions,
    OpenFleetList,
    /// Open the `/fleet` roster — the saved-party view of the agent team.
    OpenFleetRoster,
    /// Open the selected v2 Fleet editor, or legacy profile setup when no
    /// named Fleet is selected.
    OpenFleetSetup,
    /// `/fleet add`: validate the provider against the live config, write
    /// the member rows, and mark the engine roster stale.
    FleetAddModel {
        provider: String,
        model: String,
        roles: Vec<String>,
    },
    /// `/fleet remove`: drop every member row pinning the route and mark the
    /// engine roster stale.
    FleetRemoveModel {
        provider: String,
        model: String,
    },
    /// Open the `/hotbar` setup wizard.
    OpenHotbarSetup,
    /// Open the constitution-first `/setup` wizard shell.
    OpenSetupWizard,
    /// Open the constitution-first `/setup` wizard at a specific step.
    OpenSetupWizardAt {
        step: codewhale_config::SetupStep,
    },
    /// Record that the bundled/default constitution should be used.
    UseBundledConstitution,
    OpenConstitutionManager {
        review: bool,
    },
    /// Open the exact effective base-prompt preview for the next turn (#3928).
    ///
    /// Handled where the session config lives, so the preview is built by the
    /// same function the dispatch path uses. Human-only: it issues no provider
    /// request and expands no tool catalog.
    PreviewEffectiveBasePrompt,
    /// Disable the Hotbar: persist `hotbar = []` and clear the live slots.
    DisableHotbar,
    /// Restore the default recommended Hotbar slots: remove the `hotbar` key so
    /// the resolver falls back to the built-in defaults.
    RestoreHotbarDefaults,
    /// Open an external URL in the system browser.
    OpenExternalUrl {
        url: String,
        label: String,
    },
    /// Run an extension command in the extension host (`/name input`). The UI
    /// event loop awaits it, then shows its text and/or submits its prompt
    /// as the user's next message.
    RunExtensionCommand {
        command: codewhale_engine::extension_host::command::ExtensionCommandRef,
        name: String,
        input: String,
    },
    /// Send a message to the AI (normal chat mode).
    SendMessage(String),
    /// Same-session rollback. A retry is admitted only after the Engine
    /// acknowledges this history and its persisted snapshot is durable.
    ConversationUndo {
        sync: codewhale_command_contract::facets::SessionSyncPayload,
        restored_files: usize,
        retry_input: Option<String>,
        /// `retry_input` is the text of a pending `/edit`, already taken from
        /// the composer. If the rollback is refused it must go back there, with
        /// edit mode re-armed, or the user's revision is lost.
        edit_replacement: bool,
    },
    /// Send a built-in Workflow planning turn with separate user-visible text
    /// and bounded runtime guidance. Draft instructions carry a typed marker
    /// that makes the dispatch path expose no tools for that turn.
    WorkflowInstruction {
        display: String,
        instruction: String,
    },
    /// Cancel a running sub-agent through the engine manager.
    CancelSubAgent {
        agent_id: String,
    },
    /// Update the runtime goal status (`/goal pause|resume|clear|…`) without
    /// dispatching a model turn. The UI layer translates this into
    /// `Op::SetGoalStatus`.
    SetGoalStatus {
        status: codewhale_engine::tools::goal::GoalStatus,
        clear: bool,
    },
    /// Set or replace the goal objective (`/goal <objective>`). The engine
    /// owns the goal and starts the first goal turn itself as runtime
    /// steering; the objective is never sent as a raw user message.
    SetGoalObjective {
        objective: String,
        token_budget: Option<u32>,
    },
    ListSubAgents,
    AgentProfiles {
        arguments: String,
    },
    /// Ask the engine to describe the exact next outbound request
    /// (`/preview-request`, #1004). The engine is the authority: only it can
    /// rebuild the current tool catalog, MCP state, gates, and resolved route.
    PreviewOutboundRequest {
        /// Render the manifest as JSON instead of the human-readable table.
        json: bool,
        /// Render the exact base prompt only. Never includes runtime/system layers.
        base_prompt_only: bool,
        /// Optional text used only to resolve `auto` reasoning/routing. Never
        /// added to the conversation and never sent to a provider.
        hypothetical_prompt: Option<String>,
    },
    /// Show bounded read-only text without copying it into transcript history.
    OpenTextPager {
        title: String,
        content: String,
    },
    /// Show a unified diff in a pager with the transcript's diff rendering,
    /// without copying it into transcript history (`/diff`).
    OpenDiffPager {
        title: String,
        diff: String,
    },
    /// Review a host-generated command; the pager carries its exact token
    /// through explicit confirmation and the normal command dispatcher.
    OpenCommandReview {
        title: String,
        content: String,
        details: Option<String>,
        command: String,
    },
    /// Router setup (`/router`, `/model router`, #6525): open the view, test a
    /// preset with one routing call, or save one to `[auto.router]`.
    RouterSetup {
        request: crate::tui::views::router_setup::RouterRequest,
    },
    /// Live remaining-credit lookup for prepaid providers (`/balance`).
    FetchBalance,
    FetchModels,
    /// Check for a newer public model list now (#4187).
    RefreshModelsDevCatalog,
    CacheWarmup,
    /// Switch the active LLM backend (DeepSeek vs NVIDIA NIM) without
    /// restarting the process. The runtime rebuilds its API client from
    /// the updated config. `model` overrides the post-switch model
    /// (already normalized but not yet provider-prefixed).
    SwitchProvider {
        provider: codewhale_config::ProviderId,
        model: Option<String>,
    },
    /// Switch provider+model through the same apply path as a `/model` route
    /// row. Used by Hotbar route slots so dispatch does not hand-mutate config.
    SwitchModelRoute {
        identity: codewhale_runtime::config::ProviderIdentity,
        model: String,
    },
    UpdateCompaction(CompactionConfig),
    UpdateStreamChunkTimeout(u64),
    UpdateSubagentRuntimeConfig {
        enabled: bool,
        max_subagents: usize,
        launch_concurrency: usize,
        max_spawn_depth: u32,
        api_timeout_secs: u64,
        heartbeat_timeout_secs: u64,
    },
    /// Apply `/config search.provider` to the live Config and engine.
    UpdateSearchProvider {
        provider: Option<codewhale_runtime::config::SearchProvider>,
        session_only: bool,
    },
    /// Apply `/config prompt_suggestion` to the live Config.
    UpdatePromptSuggestion {
        enabled: bool,
    },
    SetAutoReviewReviewerModel {
        reviewer_model: Option<String>,
    },
    /// Apply one `/config notifications` scalar to the live Config.
    UpdateNotification {
        update: codewhale_config::notifications::NotificationConfigUpdate,
    },
    /// Enable or disable the background advisor watcher for this session (#3982).
    SetAdvisorEnabled {
        enabled: bool,
    },
    /// Open the live transcript overlay through a terminal-safe command path.
    OpenLiveTranscript,
    /// Open the whole-turn inspector (Ctrl+Alt+O, /turn inspect).
    OpenTurnInspector,
    OpenContextInspector,
    SetActiveModelContextWindow {
        tokens: Option<u32>,
    },
    CompactContext {
        /// Optional user focus from `/compact <focus>`, forwarded into the
        /// successor-brief summary prompt.
        focus: Option<String>,
    },
    PurgeContext,
    TaskAdd {
        prompt: String,
    },
    TaskList,
    TaskShow {
        id: String,
    },
    TaskCancel {
        id: String,
    },
    Automation(AutomationAction),
    ShellJob(ShellJobAction),
    Mcp(McpUiAction),
    /// Switch to a different config profile without restarting.
    SwitchProfile {
        /// Profile name to load.
        profile: String,
    },
    /// Switch the workspace used by tools, hooks, tasks, and session metadata.
    SwitchWorkspace {
        workspace: PathBuf,
    },
    /// Record from the microphone and route the transcription into the
    /// composer (or auto-send it). Emitted by `/voice` and the voice hotbar
    /// action; handled in the UI event loop where the live `Config` supplies
    /// provider credentials.
    VoiceCapture,
    /// Upload an already-rendered, redacted session page as a secret gist.
    /// Emitted only by `/share confirm`.
    ShareSession {
        html: String,
    },
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AutomationAction {
    /// Open the automations room, optionally focused on one id.
    Open {
        focus: Option<String>,
    },
    List,
    Show(String),
    Pause(String),
    Resume(String),
    Adopt(String),
    Settle {
        id: String,
        run_id: String,
        confirmed: bool,
    },
    Delete {
        id: String,
        confirmation: Option<String>,
    },
    Run(String),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ShellJobAction {
    List,
    Show {
        id: String,
    },
    SendStdin {
        id: String,
        input: String,
        close: bool,
    },
    Cancel {
        id: String,
    },
    CancelAll,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum McpUiAction {
    Show,
    Init {
        force: bool,
    },
    AddStdio {
        name: String,
        command: String,
        args: Vec<String>,
    },
    AddHttp {
        name: String,
        url: String,
        transport: Option<String>,
    },
    AddCatalog {
        connection: Box<codewhale_engine::mcp::connector_catalog::CatalogConnection>,
    },
    RefreshCatalog,
    Enable {
        name: String,
    },
    Disable {
        name: String,
    },
    Remove {
        name: String,
    },
    Login {
        name: String,
        scopes: Vec<String>,
    },
    Reconnect {
        name: String,
    },
    SwitchAccount {
        name: String,
    },
    Logout {
        name: String,
    },
    /// Retry one failed/timed-out server through the engine-owned live pool.
    Retry {
        name: String,
    },
    /// List consent-gated external MCP import candidates with provenance.
    ImportList,
    /// Approve importing one discovered external server into user mcp.json.
    ImportApprove {
        name: String,
    },
    /// Decline an external candidate (durable until source content changes).
    ImportDecline {
        name: String,
    },
    ProjectReview,
    ProjectApprove {
        digest: String,
    },
    ProjectRevoke,
    Validate,
    /// Report this server's last observed state without starting a new pool.
    Diagnose {
        name: String,
    },
    Reload,
}
