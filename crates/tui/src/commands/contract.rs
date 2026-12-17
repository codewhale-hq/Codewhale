//! FEAT-015 TUI command-boundary surface.
//!
//! This module holds the TUI-owned pieces of the staged command migration:
//! the pending-frontier projection (D4), the capability facet adapters
//! (D1), boundary-value and localization-key mappings (D3/D8), the envelope
//! construction helper (D1), and the seam helpers (D7-D9). It is deliberately
//! the only new TUI module for the migration surface; the production
//! registry/dispatch stay in `traits.rs` / `mod.rs`.
//!
//! FEAT-015 does NOT migrate any production command. The adapters below wrap
//! App-owned state behind the FEAT-014 contract shapes so later FEATs
//! (FEAT-018+) can adopt them one group at a time. Handlers only ever see
//! `&mut dyn` facets — concrete `App` is never exposed through an envelope.
//!
//! ## Authoritative host-proxy design (D1)
//!
//! `CommandContexts` has independently optional facet slots, all
//! constructed here. The diagnostics adapter joins the host bundle in FEAT-029. Important behavior (mode transitions, model
//! invalidation, cost accounting, skill refresh) is authoritative on `App`. The adapters therefore share a
//! synchronous TUI-owned host proxy. Each trait call borrows `App` only for the
//! duration of that call and delegates to the real operation; handlers still
//! receive only portable facets and can never name concrete TUI state.
//!
//! ## Dead-code note
//!
//! FEAT-015 intentionally wires no production contextual command. Some bridge
//! helpers remain production-dead until the first slice migrates (FEAT-018+),
//! so this transitional module keeps a bounded dead-code allow.

use crate::commands::groups::plugins::render::ReviewTextContext;
use std::cell::RefCell;
use std::path::{Path, PathBuf};
use std::rc::Rc;

mod composer;
mod config_main;
pub(crate) mod constitution;
mod core_navigation;
mod core_policy;
mod fleet_lane;
mod hooks;
mod model_reference;
mod model_setup;
mod workflow;
use core_navigation::{NavigationAdapter, VoiceInputAdapter};
use fleet_lane::{FleetAdapter, LaneAdapter};
pub(in crate::commands) mod config_policy;
#[cfg(test)]
mod config_policy_baseline;
use config_main::{ConfigAdapter, LoginAdapter, PetAdapter, TrustAdapter, WorkSurfaceAdapter};
use config_policy::{ConfigStatusAdapter, PermissionsAdapter};
mod debug_diagnostics;
pub(in crate::commands) mod debug_operations;
use debug_operations::DebugOperationsAdapter;
pub(in crate::commands) mod config_messages;
mod config_policy_messages;
#[cfg(test)]
pub(crate) use debug_diagnostics::CostComponents as DebugCostComponents;
use debug_diagnostics::DebugDiagnosticsAdapter;
#[cfg(test)]
pub(crate) use debug_diagnostics::warmup_key as project_debug_warmup_key;

use codewhale_command_contract::facets::{
    CommandApprovalState, CommandCostContext, CommandMediaContext, CommandMemoryContext,
    CommandModePolicyContext, CommandModelContext, CommandPluginContext,
    CommandPresentationContext, CommandProjectContext, CommandSessionContext,
    CommandSessionControlContext, CommandSessionLifecycleContext, CommandSkillGroupContext,
    CommandSkillsContext, CommandSystemPromptContext, CommandWorkspaceContext, HostedWorkTarget,
    MediaAttachmentReceipt, MemoryDelete, MemoryDeleteScope, MemoryExport, MemoryGetOutcome,
    MemoryHit, MemoryImportOutcome, MemoryReindex, MemoryRememberTarget, MemoryRemembered,
    MemoryStatus, PlanProjection, PlanSections, PlanStep, PlanStepStatus, PluginDetail,
    PluginDiagnostic, PluginDiagnosticLevel, PluginEarlierReview, PluginExportReceipt,
    PluginHostServiceDetail, PluginLegacyScan, PluginLegacyTool, PluginManagedCandidate,
    PluginManagedScan, PluginMarketplaceAddReceipt, PluginMarketplaceCandidate,
    PluginMarketplaceCatalog, PluginMarketplaceInstallPlan, PluginMarketplaceState,
    PluginMcpServerDetail, PluginMcpTransport, PluginMutationOutcome, PluginMutationReceipt,
    PluginSuggestion, PluginSummary, ProjectGoalState, ProjectGoalStatus, RelayProjection,
    RemoteLink, RemoteOpenOutcome, RemoteRegistryOutcome, RemoteSkillEntry, RemoteStartInfo,
    ResumeImportReceipt, ResumeSource, ReviewOutcome, SessionArchiveReceipt, SessionBranchOutcome,
    SessionForkFromReceipt, SessionForkReceipt, SessionNewReceipt, SessionSaveReceipt,
    SessionSyncPayload, SessionTitleReceipt, SkillActivationError, SkillActivationOutcome,
    SkillBundledTier, SkillEntry, SkillMutationOutcome, SkillMutationReceipt, SkillRecommendation,
    SkillRegistryProjection, SkillSourceKind, SkillSyncEntry, SkillSyncOutcome, SkillTargetScope,
    SnapshotEntry, TitleReport, TitleSource, TodoProjection, TreeBodyProjection,
};
use codewhale_command_contract::facets::{
    CommandSessionExportContext, ConversationExportProjection, ExportBlock, ExportMessage,
    ExportMetadata, ExportTurnOutcome, HistoryEntry, RestorePointProjection, RestoreSnapshot,
    ToolCallerProjection, TranscriptProjection, TurnHandoffProjection,
};
#[cfg(test)]
use codewhale_command_contract::handler::ContextParts;
use codewhale_command_contract::handler::{CommandCapabilities, CommandContexts};
use codewhale_command_contract::types::{
    CommandApprovalMode, CommandCurrency, CommandMode, CommandProviderId,
};
use codewhale_config::AppMode;
use codewhale_core::request::{ContentBlock, Message, SystemPrompt};
use codewhale_execpolicy::ApprovalMode;

use crate::commands::groups::plugins::plugin_network_policy;

use crate::tui::app::App;
use crate::tui::history::HistoryCell;
use codewhale_config::pricing::CostCurrency;
use codewhale_dependencies::ExternalTool as _;
use codewhale_localization::{Locale, MessageId, tr};
use codewhale_net::network_policy::NetworkPolicy;

// ---------------------------------------------------------------------------
// Pending frontier projection (D4)
// ---------------------------------------------------------------------------

/// Sorted, unique frontier of command groups that still use concrete-`App`
/// handlers. This is the TUI-visible projection of the checked-in migration
/// topology (`scripts/command-migration-topology.json`); the CI gate performs
/// the authoritative bidirectional source scan against that artifact.
///
/// Not referenced by production dispatch code — the fail-closed Python gate
/// (`scripts/check-command-migration-manifest.py`) reads this exact
/// declaration by source regex and the Rust frontier tests assert it.
#[cfg(test)]
pub(crate) const PENDING_GROUPS: &[&str] = &[];

// ---------------------------------------------------------------------------
// Boundary-value mappings (D8)
// ---------------------------------------------------------------------------

/// Map the TUI operating mode onto the portable command boundary value.
pub(crate) fn to_command_mode(mode: AppMode) -> CommandMode {
    match mode {
        AppMode::Agent => CommandMode::Agent,
        AppMode::Plan => CommandMode::Plan,
    }
}

pub(crate) fn from_command_mode(mode: CommandMode) -> AppMode {
    match mode {
        CommandMode::Agent => AppMode::Agent,
        CommandMode::Plan => AppMode::Plan,
    }
}

/// Map the TUI approval posture onto the portable command boundary value.
pub(crate) fn to_command_approval(mode: ApprovalMode) -> CommandApprovalMode {
    match mode {
        ApprovalMode::Auto => CommandApprovalMode::Auto,
        ApprovalMode::Bypass => CommandApprovalMode::Bypass,
        ApprovalMode::Suggest => CommandApprovalMode::Suggest,
        ApprovalMode::AcceptEdits => CommandApprovalMode::AcceptEdits,
        ApprovalMode::Never => CommandApprovalMode::Never,
    }
}

/// Map the TUI cost-display currency onto the portable command boundary value.
pub(crate) fn to_command_currency(currency: CostCurrency) -> CommandCurrency {
    match currency {
        CostCurrency::Usd => CommandCurrency::Usd,
        CostCurrency::Cny => CommandCurrency::Cny,
    }
}

fn from_command_currency(currency: CommandCurrency) -> CostCurrency {
    match currency {
        CommandCurrency::Usd => CostCurrency::Usd,
        CommandCurrency::Cny => CostCurrency::Cny,
    }
}

/// Stable provider identity text at the command boundary.
///
/// The TUI persists either the canonical `ProviderKind::as_str()` spelling or —
/// for named custom providers — the exact configured identity text. This
/// function never leaks URLs, credentials, or filesystem paths.
pub(crate) fn to_provider_id(identity: &str) -> CommandProviderId {
    CommandProviderId(identity.to_string())
}

/// Bridge a portable metadata description key onto the TUI localization id.
///
/// The key convention (D3) is mechanical: the contract key equals the
/// snake_case of the [`MessageId`] variant name. The match table is the
/// authoritative bridge; unknown keys fail deterministically.
pub(crate) fn key_to_message_id(key: &'static str) -> Option<MessageId> {
    Some(match key {
        "cmd_advisor_description" => MessageId::CmdAdvisorDescription,
        "cmd_agent_description" => MessageId::CmdAgentDescription,
        "cmd_anchor_description" => MessageId::CmdAnchorDescription,
        "cmd_attach_description" => MessageId::CmdAttachDescription,
        "cmd_auto_description" => MessageId::CmdAutoDescription,
        "cmd_auth_description" => MessageId::CmdAuthDescription,
        "cmd_automation_description" => MessageId::CmdAutomationDescription,
        "cmd_balance_description" => MessageId::CmdBalanceDescription,
        "cmd_branch_description" => MessageId::CmdBranchDescription,
        "cmd_cache_description" => MessageId::CmdCacheDescription,
        "cmd_change_description" => MessageId::CmdChangeDescription,
        "cmd_copy_description" => MessageId::CmdCopyDescription,
        "cmd_clear_description" => MessageId::CmdClearDescription,
        "cmd_color_description" => MessageId::CmdColorDescription,
        "cmd_compact_description" => MessageId::CmdCompactDescription,
        "cmd_config_description" => MessageId::CmdConfigDescription,
        "cmd_connect_description" => MessageId::ConnectionSetupTitle,
        "cmd_disconnect_description" => MessageId::CmdDisconnectDescription,
        "cmd_constitution_description" => MessageId::CmdConstitutionDescription,
        "cmd_context_description" => MessageId::CmdContextDescription,
        "cmd_cost_description" => MessageId::CmdCostDescription,
        "cmd_dashboard_description" => MessageId::CmdDashboardDescription,
        "cmd_diff_description" => MessageId::CmdDiffDescription,
        "cmd_edit_description" => MessageId::CmdEditDescription,
        "cmd_effort_description" => MessageId::CmdEffortDescription,
        "cmd_exit_description" => MessageId::CmdExitDescription,
        "cmd_export_description" => MessageId::CmdExportDescription,
        "cmd_feedback_description" => MessageId::CmdFeedbackDescription,
        "cmd_fleet_description" => MessageId::CmdFleetDescription,
        "cmd_fork_description" => MessageId::CmdForkDescription,
        "cmd_goal_description" => MessageId::CmdGoalDescription,
        "cmd_help_description" => MessageId::CmdHelpDescription,
        "cmd_hf_description" => MessageId::CmdHfDescription,
        "cmd_home_description" => MessageId::CmdHomeDescription,
        "cmd_overview_description" => MessageId::CmdOverviewDescription,
        "cmd_hooks_description" => MessageId::CmdHooksDescription,
        "cmd_import_claude_description" => MessageId::CmdImportClaudeDescription,
        "cmd_hotbar_description" => MessageId::CmdHotbarDescription,
        "cmd_init_description" => MessageId::CmdInitDescription,
        "cmd_jobs_description" => MessageId::CmdJobsDescription,
        "cmd_lane_description" => MessageId::CmdLaneDescription,
        "cmd_links_description" => MessageId::CmdLinksDescription,
        "cmd_load_description" => MessageId::CmdLoadDescription,
        "cmd_login_description" => MessageId::CmdLoginDescription,
        "cmd_logout_description" => MessageId::CmdLogoutDescription,
        "cmd_lsp_description" => MessageId::CmdLspDescription,
        "cmd_mcp_description" => MessageId::CmdMcpDescription,
        "cmd_memory_description" => MessageId::CmdMemoryDescription,
        "cmd_mode_description" => MessageId::CmdModeDescription,
        "cmd_model_db_description" => MessageId::CmdModelDbDescription,
        "cmd_router_description" => MessageId::CmdRouterDescription,
        "cmd_model_description" => MessageId::CmdModelDescription,
        "cmd_models_description" => MessageId::CmdModelsDescription,
        "cmd_network_description" => MessageId::CmdNetworkDescription,
        "cmd_new_description" => MessageId::CmdNewDescription,
        "cmd_note_description" => MessageId::CmdNoteDescription,
        "cmd_permissions_description" => MessageId::CmdPermissionsDescription,
        "cmd_pet_description" => MessageId::CmdPetDescription,
        "cmd_pin_description" => MessageId::CmdPinDescription,
        "cmd_plugin_description" => MessageId::CmdPluginDescription,
        "cmd_plugin_detail_description" => MessageId::CmdPluginDetailDescription,
        "cmd_preview_request_description" => MessageId::CmdPreviewRequestDescription,
        "cmd_profile_description" => MessageId::CmdProfileDescription,
        "cmd_provider_description" => MessageId::CmdProviderDescription,
        "cmd_purge_description" => MessageId::CmdPurgeDescription,
        "cmd_queue_description" => MessageId::CmdQueueDescription,
        "cmd_relay_description" => MessageId::CmdRelayDescription,
        "cmd_remote_control_description" => MessageId::CmdRemoteControlDescription,
        "cmd_remote_env_description" => MessageId::CmdRemoteEnvDescription,
        "cmd_rename_description" => MessageId::CmdRenameDescription,
        "cmd_restore_description" => MessageId::CmdRestoreDescription,
        "cmd_resume_description" => MessageId::CmdResumeDescription,
        "cmd_role_description" => MessageId::CmdRoleDescription,
        "cmd_receipts_description" => MessageId::CmdReceiptsDescription,
        "cmd_retry_description" => MessageId::CmdRetryDescription,
        "cmd_review_description" => MessageId::CmdReviewDescription,
        "cmd_rlm_description" => MessageId::CmdRlmDescription,
        "cmd_save_description" => MessageId::CmdSaveDescription,
        "cmd_sessions_description" => MessageId::CmdSessionsDescription,
        "cmd_settings_description" => MessageId::CmdSettingsDescription,
        "cmd_setup_description" => MessageId::CmdSetupDescription,
        "cmd_share_description" => MessageId::CmdShareDescription,
        "cmd_sidebar_description" => MessageId::CmdSidebarDescription,
        "cmd_skill_description" => MessageId::CmdSkillDescription,
        "cmd_skills_description" => MessageId::CmdSkillsDescription,
        "cmd_stash_description" => MessageId::CmdStashDescription,
        "cmd_status_description" => MessageId::CmdStatusDescription,
        "cmd_statusline_description" => MessageId::CmdStatuslineDescription,
        "cmd_structcopy_description" => MessageId::CmdStructcopyDescription,
        "cmd_agent_profiles_description" => MessageId::CmdAgentProfilesDescription,
        "cmd_subagents_description" => MessageId::CmdSubagentsDescription,
        "cmd_system_description" => MessageId::CmdSystemDescription,
        "cmd_task_description" => MessageId::CmdTaskDescription,
        "cmd_theme_description" => MessageId::CmdThemeDescription,
        "cmd_title_description" => MessageId::CmdTitleDescription,
        "cmd_tokens_description" => MessageId::CmdTokensDescription,
        "cmd_tools_description" => MessageId::CmdToolsDescription,
        "cmd_translate_description" => MessageId::CmdTranslateDescription,
        "cmd_tree_description" => MessageId::CmdTreeDescription,
        "cmd_trust_description" => MessageId::CmdTrustDescription,
        "cmd_turn_inspect_description" => MessageId::CmdTurnInspectDescription,
        "kb_live_transcript" => MessageId::KbLiveTranscript,
        "cmd_undo_description" => MessageId::CmdUndoDescription,
        "cmd_update_description" => MessageId::CmdUpdateDescription,
        "cmd_verbose_description" => MessageId::CmdVerboseDescription,
        "cmd_voice_control_description" => MessageId::CmdVoiceControlDescription,
        "cmd_voice_description" => MessageId::CmdVoiceDescription,
        "cmd_voice_send_description" => MessageId::CmdVoiceSendDescription,
        "cmd_workflow_description" => MessageId::CmdWorkflowDescription,
        "cmd_workflows_description" => MessageId::CmdWorkflowsDescription,
        "cmd_view_plan_description" => MessageId::CmdViewPlanDescription,
        "cmd_worktree_description" => MessageId::CmdWorktreeDescription,
        "cmd_workspace_description" => MessageId::CmdWorkspaceDescription,
        _ => return None,
    })
}

// ---------------------------------------------------------------------------
// Capability facet adapters (D1)
// ---------------------------------------------------------------------------

/// Shared TUI host hidden behind the portable command facets.
///
/// The envelope has twenty-two optional facet slots; authoritative mutation methods live on `App`. Each adapter therefore owns
/// an `Rc` clone of this synchronous host proxy. Trait calls borrow `App` only
/// for the duration of one method, delegate to the real TUI authority, and
/// return owned values. Command handlers never receive or name `App`.
struct CommandHost<'a> {
    app: RefCell<&'a mut App>,
    config: Option<&'a codewhale_runtime::config::Config>,
}

type SharedCommandHost<'a> = Rc<CommandHost<'a>>;

#[path = "session_structcopy_host.rs"]
pub(in crate::commands) mod structcopy_host;
use structcopy_host::SessionStructcopyAdapter;

// ---------------------------------------------------------------------------
// Session lifecycle adapter (FEAT-023 D4)
//
// Sole host owner of concrete lifecycle machinery for the nine lifecycle
// commands: App reads/mutations, SessionManager, saved-session creation,
// journal load/branching, filesystem persistence, work-state snapshots/
// publication, picker/view-stack construction, archive/prune, and the core
// `reset_conversation_state` call for `/new`. Every delegate reproduces the
// baseline check/mutation order exactly (blocked transitions fail before I/O,
// branching never rewrites journal history, publication failures retain their
// post-save semantics, archive state updates atomically) and returns portable
// receipts or the exact host-error text the baseline surfaces. The lifecycle
// bodies no longer live in `groups/session/session.rs`; adapter regressions and
// portable-handler tests preserve their host and presentation contracts.
// ---------------------------------------------------------------------------
pub(crate) struct SessionLifecycleAdapter<'a> {
    host: SharedCommandHost<'a>,
}

impl CommandSessionLifecycleContext for SessionLifecycleAdapter<'_> {
    fn transition_blocked(&self) -> bool {
        self.host.app.borrow().session_transition_blocked()
    }

    fn transition_blockers(&self) -> Vec<String> {
        self.host.app.borrow().session_transition_blockers()
    }

    fn branch_current_leaf_hint(&self) -> Option<String> {
        let session_id = self.host.app.borrow().current_session_id.clone()?;
        run_owner_blocking(move || {
            let Ok(manager) = codewhale_engine::session_manager::SessionManager::default_location()
            else {
                return Ok(None);
            };
            let Ok(mut session) = manager.load_session(&session_id) else {
                return Ok(None);
            };
            session.ensure_journal();
            Ok(session
                .journal
                .as_ref()
                .and_then(|journal| journal.leaf_id.clone()))
        })
        .ok()
        .flatten()
    }

    fn branch_to(&mut self, entry_id: &str) -> Result<SessionBranchOutcome, String> {
        let mut app = self.host.app.borrow_mut();
        let session_id = match app.current_session_id.clone() {
            Some(id) => id,
            None => {
                return Err(
                    "No active session to branch. Resume or create a session first.".to_string(),
                );
            }
        };
        let manager = match codewhale_engine::session_manager::SessionManager::default_location() {
            Ok(m) => m,
            Err(e) => return Err(format!("could not open sessions directory: {e}")),
        };
        crate::tui::persistence_actor::flush_before_transition()?;
        let source = app
            .session_write_receipt
            .as_ref()
            .ok_or_else(|| {
                "Session source was not admitted; reopen its managed record before branching"
                    .to_string()
            })?
            .capture(codewhale_engine::session_manager::SessionWriteOwner::control())
            .map_err(|error| error.to_string())?;
        let load_id = session_id.clone();
        let entry_id = entry_id.to_string();
        let (mut session, publication, journal_len_before) = run_owner_blocking(move || {
            let mut session = match manager.load_session(&load_id) {
                Ok(s) => s,
                Err(e) => return Err(format!("could not load session {load_id}: {e}")),
            };
            session.write_receipt = Some(source);
            session.ensure_journal();
            let journal_len_before = session
                .journal
                .as_ref()
                .map(|j| j.entries.len())
                .unwrap_or(0);
            if let Err(e) = manager.restore_archived_journal_chain(&mut session, &entry_id) {
                return Err(format!(
                    "branch failed: could not restore {entry_id} from the session's journal archive: {e}"
                ));
            }
            match session.journal_branch_to(&entry_id) {
                Ok(()) => {}
                Err(e) => {
                    return Err(format!(
                        "branch failed: {e}. Use `/tree` to see valid entry ids."
                    ));
                }
            }
            let publication = manager.publish_session(&session).map_err(|error| {
                format!("branch could not be persisted; active conversation unchanged: {error}")
            })?;
            Ok((session, publication, journal_len_before))
        })?;
        session.adopt_publication(&publication);
        app.restore_api_messages(session.messages.clone(), &session);
        let leaf_display = session
            .leaf_id
            .clone()
            .unwrap_or_else(|| "(none)".to_string());
        app.clear_history();
        app.session_turn_outcomes = session.turn_outcomes.clone();
        app.delegated_writes = session
            .delegated_writes
            .iter()
            .map(|(seq, paths)| ((session_id.clone(), *seq), paths.iter().cloned().collect()))
            .collect();
        app.session_artifacts = session.artifacts.clone();
        app.session_context_references = session.context_references.clone();
        let restore_workspace = app.workspace.clone();
        let restore_locale = app.ui_locale;
        let restored_cells: Vec<_> = session
            .messages
            .iter()
            .flat_map(|message| {
                crate::tui::history::history_cells_from_message_in_workspace(
                    message,
                    &session.messages,
                    &restore_workspace,
                    restore_locale,
                )
            })
            .collect();
        app.extend_history(restored_cells);
        app.scroll_to_bottom();
        Ok(SessionBranchOutcome {
            leaf_display,
            journal_entries_before: journal_len_before,
            sync: SessionSyncPayload {
                session_id: Some(session_id),
                messages: session.messages,
                system_prompt: app.system_prompt.clone(),
                model: app.model.clone(),
                workspace: app.workspace.clone(),
                mode: to_command_mode(app.mode),
                agent_preset: app.agent_preset(),
            },
        })
    }

    fn tree_body(&self) -> Result<TreeBodyProjection, String> {
        let manager = match codewhale_engine::session_manager::SessionManager::default_location() {
            Ok(m) => m,
            Err(e) => return Err(format!("could not open sessions directory: {e}")),
        };
        let session_id = self.host.app.borrow().current_session_id.clone();
        let journal = match session_id {
            Some(session_id) => run_owner_blocking(move || {
                let Ok(mut session) = manager.load_session(&session_id) else {
                    return Ok(None);
                };
                session.ensure_journal();
                let Some(journal) = session.journal.as_ref() else {
                    return Ok(None);
                };
                let mut rendered = codewhale_runtime::session_tree::render_tree(journal);
                match manager.journal_archive_summary(&session_id) {
                    Ok(Some(summary)) if summary.unique_entries > 0 => {
                        let size = if summary.total_bytes >= 1_048_576 {
                            format!("{:.1} MiB", summary.total_bytes as f64 / 1_048_576.0)
                        } else if summary.total_bytes >= 1_024 {
                            format!("{:.1} KiB", summary.total_bytes as f64 / 1_024.0)
                        } else {
                            format!("{} B", summary.total_bytes)
                        };
                        rendered.push_str(&format!(
                            "{} archived entries are stored in {}/ ({size}, {} segment(s), not drawn); `/branch <id>` restores one.\n",
                            summary.unique_entries,
                            codewhale_engine::session_manager::JOURNAL_ARCHIVE_DIR,
                            summary.segment_count,
                        ));
                    }
                    Ok(_) => {}
                    Err(e) => {
                        rendered.push_str(&format!("journal archive could not be read: {e}\n"));
                    }
                }
                Ok(Some(TreeBodyProjection::Journal { rendered }))
            })?,
            None => return Ok(TreeBodyProjection::NoSession),
        };
        if let Some(journal) = journal {
            return Ok(journal);
        }
        let app = self.host.app.borrow();
        if app.api_messages.is_empty() {
            return Ok(TreeBodyProjection::EmptySession);
        }
        let mut rendered =
            String::from("Active branch (linear — journal will be created on save):\n");
        for (i, msg) in app.api_messages.iter().enumerate() {
            let meta_index = codewhale_models::turn_classify::turn_metadata_text(msg)
                .filter(|_| msg.role == codewhale_models::Role::User)
                .map(|(index, _)| index);
            let snippet: String = msg
                .content
                .iter()
                .enumerate()
                .filter_map(|(index, b)| match b {
                    codewhale_models::ContentBlock::Text { text, .. }
                        if Some(index) != meta_index =>
                    {
                        Some(text.as_str())
                    }
                    _ => None,
                })
                .collect::<Vec<_>>()
                .join(" ");
            let short: String = snippet.chars().take(60).collect();
            let marker = if i + 1 == app.api_messages.len() {
                "*"
            } else {
                "●"
            };
            rendered.push_str(&format!("  {marker} [{i}] {}: {short}\n", msg.role));
        }
        Ok(TreeBodyProjection::Linear { rendered })
    }

    fn save_session(
        &mut self,
        explicit_path: Option<String>,
    ) -> Result<SessionSaveReceipt, String> {
        let mut app = self.host.app.borrow_mut();
        let explicit_save_path = explicit_path.map(|path| {
            app.workspace
                .join(crate::commands::config_main_host::expand_tilde(&path))
        });

        // Explicit save must report contended Work state instead of falling
        // back to the last automatic snapshot. Reuse the canonical snapshot
        // builder after that preflight so stable IDs also retain lifecycle,
        // title, provider, and window metadata.
        app.work_state_snapshot()
            .map_err(|error| format!("Failed to snapshot Work state: {error}"))?;
        let manager = codewhale_engine::session_manager::SessionManager::default_location()
            .map_err(|error| format!("could not open sessions directory: {error}"))?;
        crate::tui::persistence_actor::flush_before_transition()?;
        let control_owner = codewhale_engine::session_manager::SessionWriteOwner::control();
        let control_source = app.session_write_receipt.clone();
        let mut session = crate::tui::ui::build_session_snapshot(&mut app, &manager)?;
        let work_owner = app.current_session_id.clone();
        // Snapshots are journal-only (#6214 T3); exports need the legacy
        // `messages` projection too.
        session.make_storage_compatible();
        let queue_transition =
            crate::tui::ui::prepare_offline_queue_transition(&app, &session.metadata.id)?;
        // C01-09: an explicit path may replace a saved session (a re-save),
        // never an arbitrary file. Whatever exists there must read as one.
        let inspect_path = explicit_save_path.clone();
        let in_place = explicit_save_path.is_none();
        let save_path = explicit_save_path.unwrap_or_else(|| {
            let dir = codewhale_engine::session_manager::default_sessions_dir()
                .unwrap_or_else(|_| app.workspace.clone());
            dir.join(format!("{}.json", session.metadata.id))
        });

        let sessions_dir = save_path
            .parent()
            .filter(|p| !p.as_os_str().is_empty())
            .map_or_else(|| app.workspace.clone(), std::path::Path::to_path_buf);
        let display_path = save_path.display().to_string();

        let (mut session, publication) = run_owner_blocking(move || {
            if let Some(path) = inspect_path.as_deref() {
                match path.symlink_metadata() {
                    Ok(_) => {
                        if let Err(error) =
                            codewhale_engine::session_manager::SessionManager::load_session_metadata(
                                path,
                            )
                        {
                            return Err(format!(
                                "Refusing to overwrite {}: the existing session could not be inspected ({error}). Choose a new path, or move that file first.",
                                path.display()
                            ));
                        }
                    }
                    Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
                    Err(error) => {
                        return Err(format!("Could not inspect {}: {error}", path.display()));
                    }
                }
            }
            std::fs::create_dir_all(&sessions_dir)
                .map_err(|e| format!("Failed to create directory: {e}"))?;
            let managed = in_place || manager.owns_session_path(&session.metadata.id, &save_path);
            if managed {
                let mut session = session;
                if let Some(source) = control_source {
                    session.write_receipt = Some(
                        source
                            .capture(control_owner)
                            .map_err(|error| error.to_string())?,
                    );
                } else {
                    session
                        .capture_publication(control_owner)
                        .map_err(|error| error.to_string())?;
                }
                let publication = manager
                    .publish_session_bounded(session.clone())
                    .map_err(|e| format!("Failed to save session: {e}"))?;
                Ok((session, Some(publication)))
            } else {
                let json = serde_json::to_string_pretty(&session)
                    .map_err(|error| format!("Failed to serialize session: {error}"))?;
                codewhale_util::utils::write_atomic(&save_path, json.as_bytes())
                    .map_err(|e| format!("Failed to save session: {e}"))?;
                Ok((session, None))
            }
        })?;
        if let Some(publication) = publication {
            session.adopt_publication(&publication);
        }
        crate::tui::ui::install_offline_queue_transition(&mut app, queue_transition);
        app.set_current_session_id(Some(session.metadata.id.clone()));
        app.session_write_receipt = session.write_receipt.clone();
        app.current_session_metadata = Some(session.metadata.clone());
        app.session_title = Some(session.metadata.title.clone());
        match app.publish_saved_work_state(work_owner.as_deref(), session.work_state.as_ref()) {
            Ok(crate::tui::app::WorkProjectionPublish::PendingNewerUpdate) => {
                app.surface_work_projection_pending();
            }
            Ok(_) => {}
            Err(err) => {
                return Err(format!(
                    "Session saved, but Work views were not published: {err}"
                ));
            }
        }
        Ok(SessionSaveReceipt {
            display_path,
            truncated_id: codewhale_engine::session_manager::truncate_id(&session.metadata.id)
                .to_string(),
        })
    }

    fn fork_active(&mut self) -> Result<SessionForkReceipt, String> {
        let mut app = self.host.app.borrow_mut();
        if app.api_messages.is_empty() {
            return Err("Nothing to fork. Send or load a message first.".to_string());
        }

        let manager = match codewhale_engine::session_manager::SessionManager::default_location() {
            Ok(manager) => manager,
            Err(err) => {
                return Err(format!("could not open sessions directory: {err}"));
            }
        };

        crate::tui::persistence_actor::flush_before_transition()?;
        let control_owner = codewhale_engine::session_manager::SessionWriteOwner::control();
        let control_source = app
            .session_write_receipt
            .as_ref()
            .map(|source| source.capture(control_owner.clone()))
            .transpose()
            .map_err(|error| error.to_string())?;
        let mut parent = crate::tui::ui::build_session_snapshot(&mut app, &manager)?;
        if let Some(source) = control_source {
            parent.write_receipt = Some(source);
        } else if parent.write_receipt.is_some() {
            parent
                .capture_publication(control_owner)
                .map_err(|error| error.to_string())?;
        }

        let work_owner = app.current_session_id.clone();
        parent.make_storage_compatible();
        let (manager, mut parent, publication) = run_owner_blocking(move || {
            let publication = manager
                .publish_session_bounded(parent.clone())
                .map_err(|error| format!("Failed to save parent session: {error}"))?;
            Ok((manager, parent, publication))
        })?;
        parent.adopt_publication(&publication);
        app.session_write_receipt = parent.write_receipt.clone();

        let fork_id = uuid::Uuid::new_v4().to_string();
        let fork_source = manager
            .expect_absent_session(&fork_id)
            .map_err(|error| error.to_string())?
            .capture(codewhale_engine::session_manager::SessionWriteOwner::control())
            .map_err(|error| error.to_string())?;
        let mut forked = parent.clone();
        forked.metadata.id = fork_id;
        forked.metadata.created_at = chrono::Utc::now();
        forked.metadata.updated_at = forked.metadata.created_at;
        forked.metadata.archived = false;
        forked.metadata.runtime_store = None;
        forked.approval_receipts.clear();
        forked.window_title = None;
        forked.composer_color = None;
        forked.fleet_coordination_mode = false;
        forked.metadata.spawn_depth = parent.metadata.spawn_depth.saturating_add(1);
        forked.metadata.mark_forked_from(&parent.metadata);
        if let Some(journal) = forked.journal.as_mut() {
            journal.spawn_depth = forked.metadata.spawn_depth;
        }
        let queue_transition =
            crate::tui::ui::prepare_offline_queue_transition(&app, &forked.metadata.id)?;

        forked.write_receipt = Some(fork_source);
        let (mut forked, publication) = run_owner_blocking(move || {
            let publication = manager
                .publish_session(&forked)
                .map_err(|error| format!("Failed to save forked session: {error}"))?;
            Ok((forked, publication))
        })?;
        forked.adopt_publication(&publication);
        match app.publish_saved_work_state(work_owner.as_deref(), parent.work_state.as_ref()) {
            Ok(crate::tui::app::WorkProjectionPublish::PendingNewerUpdate) => {
                return Err(format!(
                    "Parent and fork {} were saved; the active session did not change because a newer Work update remains pending",
                    forked.metadata.id
                ));
            }
            Ok(_) => {}
            Err(err) => {
                return Err(format!(
                    "Parent and fork {} were saved; the active session did not change because Work views were not published: {err}",
                    forked.metadata.id
                ));
            }
        }

        crate::tui::ui::install_offline_queue_transition(&mut app, queue_transition);
        app.set_current_session_id(Some(forked.metadata.id.clone()));
        app.current_session_metadata = Some(forked.metadata.clone());
        app.restore_api_messages(forked.messages.clone(), &forked);
        app.session_title = Some(forked.metadata.title.clone());
        // A fork starts as its own session: no inherited tab/window title.
        app.window_title = None;
        app.composer_color = None;
        app.fleet_coordination_mode = false;
        let fork_id = forked.metadata.id.clone();
        let parent_label =
            codewhale_engine::session_manager::truncate_id(&parent.metadata.id).to_string();
        let fork_label = codewhale_engine::session_manager::truncate_id(&fork_id).to_string();
        let mode = to_command_mode(app.mode);
        Ok(SessionForkReceipt {
            parent_label,
            fork_label,
            sync: SessionSyncPayload {
                session_id: Some(fork_id),
                messages: app.api_messages.as_ref().clone(),
                system_prompt: app.system_prompt.clone(),
                model: app.model.clone(),
                workspace: app.workspace.clone(),
                mode,
                agent_preset: app.agent_preset(),
            },
        })
    }

    fn fork_from(&mut self, session_id_or_prefix: &str) -> Result<SessionForkFromReceipt, String> {
        let mut config = self
            .host
            .config
            .ok_or_else(|| "The fork command has no active provider configuration.".to_string())?
            .clone();
        let mut app = self.host.app.borrow_mut();
        let manager = match codewhale_engine::session_manager::SessionManager::default_location() {
            Ok(m) => m,
            Err(err) => {
                return Err(format!("could not open sessions directory: {err}"));
            }
        };
        let source_id = session_id_or_prefix.to_string();
        let (manager, mut source_session) = run_owner_blocking(move || {
            let source = manager
                .load_session(&source_id)
                .or_else(|_| manager.load_session_by_prefix(&source_id));
            match source {
                Ok(session) => Ok((manager, session)),
                Err(error) => Err(format!("could not load session '{source_id}': {error}")),
            }
        })?;
        source_session.ensure_journal();
        let journal = source_session.journal.clone().unwrap_or_else(|| {
            codewhale_runtime::session_tree::SessionJournal::from_messages(
                source_session.messages.clone(),
                source_session.metadata.spawn_depth,
            )
        });
        let fork_id = uuid::Uuid::new_v4().to_string();
        let fork_source = manager
            .expect_absent_session(&fork_id)
            .map_err(|error| error.to_string())?
            .capture(codewhale_engine::session_manager::SessionWriteOwner::control())
            .map_err(|error| error.to_string())?;
        let forked_journal = journal.fork_from(None).unwrap_or_else(|_| {
            codewhale_runtime::session_tree::SessionJournal::with_spawn_depth(
                source_session.metadata.spawn_depth.saturating_add(1),
            )
        });
        let messages = forked_journal.to_messages();
        let mut forked = codewhale_engine::session_manager::create_saved_session_with_id_and_mode(
            fork_id,
            &messages,
            &source_session.metadata.model,
            &app.workspace,
            source_session.metadata.total_tokens,
            source_session
                .system_prompt
                .as_ref()
                .map(|s| codewhale_models::SystemPrompt::Text(s.clone()))
                .as_ref(),
            source_session.metadata.mode.as_deref(),
        );
        forked.journal = Some(forked_journal);
        forked.leaf_id = forked.journal.as_ref().and_then(|j| j.leaf_id.clone());
        forked.messages = messages;
        forked.agent_preset = source_session.agent_preset.clone();
        forked.metadata.spawn_depth = forked.journal.as_ref().map(|j| j.spawn_depth).unwrap_or(0);
        forked.metadata.parent_session_id = Some(source_session.metadata.id.clone());
        forked.metadata.forked_from_message_count = Some(source_session.metadata.message_count);
        forked.metadata.set_model_provider_route(
            source_session.metadata.model_provider.as_str(),
            source_session.metadata.model_provider_id.as_deref(),
        );
        forked.metadata.exec_route_binding = source_session.metadata.exec_route_binding.clone();
        forked.metadata.copy_cost_from(&source_session.metadata);
        forked.context_references = source_session.context_references.clone();
        forked.artifacts = source_session.artifacts.clone();
        forked.work_state = source_session.work_state.clone();
        forked.last_auto_route = source_session.last_auto_route.clone();
        forked.write_receipt = Some(fork_source);
        let (mut forked, publication) = run_owner_blocking(move || {
            let publication = manager
                .publish_session(&forked)
                .map_err(|error| format!("Failed to save forked session: {error}"))?;
            Ok((forked, publication))
        })?;
        forked.adopt_publication(&publication);
        let parent_label =
            codewhale_engine::session_manager::truncate_id(&source_session.metadata.id).to_string();
        let fork_label =
            codewhale_engine::session_manager::truncate_id(&forked.metadata.id).to_string();
        let spawn_depth = forked.metadata.spawn_depth;
        crate::tui::ui::apply_loaded_session_with_goal(&mut app, &mut config, forked, None)?;
        let mode = to_command_mode(app.mode);
        Ok(SessionForkFromReceipt {
            parent_label,
            fork_label,
            spawn_depth: spawn_depth.into(),
            sync: SessionSyncPayload {
                session_id: app.current_session_id.clone(),
                messages: app.api_messages.as_ref().clone(),
                system_prompt: app.system_prompt.clone(),
                model: app.model.clone(),
                workspace: app.workspace.clone(),
                mode,
                agent_preset: app.agent_preset(),
            },
        })
    }

    fn fresh_session(
        &mut self,
        force: bool,
        conversation_mode: Option<&str>,
        role: Option<&str>,
    ) -> Result<SessionNewReceipt, String> {
        let app = self.host.app.borrow();
        // Synchronous by design: the command layer runs on the TUI's own loop,
        // not on an async worker, and the read is byte-bounded.
        if let Some(role_id) = role.map(str::trim).filter(|id| !id.is_empty())
            && let Err(refusal) = codewhale_engine::session_roles::resolve(role_id, &app.workspace)
        {
            return Err(refusal.to_string());
        }
        let agent_preset = match conversation_mode {
            None => None,
            Some(id) => {
                let table = crate::tui::conversation_mode::current_table_blocking(self.host.config);
                match crate::tui::conversation_mode::resolve(app.ui_locale, &table, id) {
                    crate::tui::conversation_mode::Resolution::Unknown(message) => {
                        return Err(message);
                    }
                    crate::tui::conversation_mode::Resolution::Unavailable { name, reason } => {
                        return Err(crate::tui::conversation_mode::unavailable_message(
                            app.ui_locale,
                            &name,
                            &reason,
                        ));
                    }
                    crate::tui::conversation_mode::Resolution::Ready { stored, .. } => stored,
                }
            }
        };
        if !force {
            let mut blockers: Vec<&'static str> = Vec::new();
            if !app.input.trim().is_empty() {
                blockers.push("the composer has unsent text");
            }
            if !app.queued_messages.is_empty() || app.queued_draft.is_some() {
                blockers.push("queued messages are pending");
            }
            if !blockers.is_empty() {
                return Err(format!(
                    "Cannot start a new session while {}. Run `/new --force` to discard pending work and start a fresh session.",
                    blockers.join(", ")
                ));
            }
        }

        app.work_state_snapshot().map_err(|_| {
            "Could not start a new session because Work state is busy; retry in a moment."
                .to_string()
        })?;
        let new_id = uuid::Uuid::new_v4().to_string();
        let mode = to_command_mode(app.mode);
        Ok(SessionNewReceipt {
            truncated_id: codewhale_engine::session_manager::truncate_id(&new_id).to_string(),
            sync: SessionSyncPayload {
                session_id: Some(new_id),
                messages: Vec::new(),
                system_prompt: None,
                model: app.model.clone(),
                workspace: app.workspace.clone(),
                mode,
                agent_preset,
            },
        })
    }

    fn load_session(&mut self, path: &str) -> Result<PathBuf, String> {
        let load_path = {
            let app = self.host.app.borrow();
            app.workspace
                .join(crate::commands::config_main_host::expand_tilde(path))
        };

        let read_path = load_path.clone();
        run_owner_blocking(move || {
            let content = read_session_file_capped(&read_path)
                .map_err(|e| format!("Failed to read session file: {e}"))?;
            let _session: codewhale_engine::session_manager::SavedSession =
                serde_json::from_str(&content)
                    .map_err(|e| format!("Failed to parse session file: {e}"))?;
            Ok(())
        })?;
        Ok(load_path)
    }

    fn open_picker(&mut self, preselected: Option<String>) {
        let mut app = self.host.app.borrow_mut();
        // Materialize the picker inputs before mutating the view stack so the
        // `RefCell` borrow of `App` is not simultaneously mutable and shared.
        let workspace = app.workspace.clone();
        let ui_locale = app.ui_locale;
        let current_id = app.current_session_id.clone();
        match preselected {
            Some(session_id) => {
                app.view_stack.push(
                    crate::tui::session_picker::SessionPickerView::new_selecting(
                        &workspace,
                        ui_locale,
                        &session_id,
                    )
                    .with_current_session(current_id.as_deref()),
                );
            }
            None => {
                app.view_stack.push(
                    crate::tui::session_picker::SessionPickerView::new(&workspace, ui_locale)
                        .with_current_session(current_id.as_deref()),
                );
            }
        }
    }

    fn set_archived(
        &mut self,
        session_id: &str,
        archived: bool,
    ) -> Result<SessionArchiveReceipt, String> {
        let verb = if archived { "archive" } else { "unarchive" };
        let mut app = self.host.app.borrow_mut();
        let manager = match codewhale_engine::session_manager::SessionManager::default_location() {
            Ok(manager) => manager,
            Err(err) => {
                return Err(format!("could not open sessions directory: {err}"));
            }
        };
        crate::tui::persistence_actor::flush_before_transition()?;
        let session_id = session_id.to_string();
        let metadata = run_owner_blocking(move || {
            manager
                .set_session_archived(
                    &session_id,
                    archived,
                    codewhale_engine::session_manager::SessionMutator::Owner,
                )
                .map_err(|err| format!("{verb} failed: {err}"))
        })?;
        app.adopt_session_mutation(&metadata);
        if let Some(cached) = app.current_session_metadata.as_mut()
            && cached.id == metadata.id
        {
            cached.archived = metadata.archived;
        }
        Ok(SessionArchiveReceipt {
            truncated_id: codewhale_engine::session_manager::truncate_id(&metadata.id).to_string(),
            title: metadata.title,
        })
    }

    fn prune_sessions(&mut self, days: u64) -> Result<usize, String> {
        let manager = match codewhale_engine::session_manager::SessionManager::default_location() {
            Ok(m) => m,
            Err(err) => {
                return Err(format!("could not open sessions directory: {err}"));
            }
        };

        let max_age = std::time::Duration::from_secs(days.saturating_mul(24 * 60 * 60));
        // Never prune the active session, even if its timestamp is stale (a
        // just-resumed session isn't re-saved until its first post-resume write).
        let keep = self.host.app.borrow().current_session_id.clone();
        run_owner_blocking(move || {
            manager
                .prune_sessions_older_than_keeping(max_age, keep.as_deref())
                .map_err(|err| format!("prune failed: {err}"))
        })
    }
}

// ---------------------------------------------------------------------------
// FEAT-024 Phase 4: relocated host machinery for the control slice.
//
// These helpers were extracted from the legacy `/remote-env` command body
// when that file became portable; they are host-owned and stay in TUI (the
// future movable group never names them).
// ---------------------------------------------------------------------------

const HOSTED_WORK_URL: &str = "https://app.codewhale.net/work";
const MAX_GIT_VALUE_BYTES: usize = 4 * 1024;

/// Validated hosted-work Git target (repo slug + checked-out branch).
#[derive(Debug, Clone, PartialEq, Eq)]
struct RemoteEnvTarget {
    repo: String,
    branch: String,
}

/// Resolve the hosted-work launcher target for a workspace: read the origin
/// URL and symbolic branch, normalize the repository slug against the
/// allowlist, and encode the launcher URL. Credentials never appear in the
/// returned values.
fn resolve_target(workspace: &Path) -> Option<RemoteEnvTarget> {
    let origin = read_git_value(
        workspace,
        &["config", "--local", "--get", "remote.origin.url"],
    )?;
    let repo = normalize_repo_slug(&origin)?;
    let branch = read_git_value(workspace, &["symbolic-ref", "--quiet", "--short", "HEAD"])?;
    if !valid_branch_name(&branch) {
        return None;
    }
    Some(RemoteEnvTarget { repo, branch })
}

fn hosted_work_url(repo: &str, branch: &str) -> String {
    format!(
        "{HOSTED_WORK_URL}?repo={}&branch={}",
        urlencoding::encode(repo),
        urlencoding::encode(branch),
    )
}

fn read_git_value(workspace: &Path, args: &[&str]) -> Option<String> {
    let mut command = codewhale_dependencies::Git::command()?;
    let output = command.arg("-C").arg(workspace).args(args).output().ok()?;
    if !output.status.success()
        || output.stdout.is_empty()
        || output.stdout.len() > MAX_GIT_VALUE_BYTES
    {
        return None;
    }
    let value = String::from_utf8(output.stdout).ok()?;
    let value = value.trim_end_matches(&['\r', '\n'][..]);
    if value.is_empty() {
        None
    } else {
        Some(value.to_string())
    }
}

fn valid_branch_name(branch: &str) -> bool {
    if branch.is_empty() || branch.len() > MAX_GIT_VALUE_BYTES {
        return false;
    }
    let Some(mut command) = codewhale_dependencies::Git::command() else {
        return false;
    };
    command
        .args(["check-ref-format", "--branch"])
        .arg(branch)
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .status()
        .is_ok_and(|status| status.success())
}

fn normalize_repo_slug(origin: &str) -> Option<String> {
    let origin = origin.trim();
    if origin.is_empty()
        || origin.len() > MAX_GIT_VALUE_BYTES
        || origin.chars().any(char::is_control)
    {
        return None;
    }

    let (host, path) = if starts_with_ascii_case(origin, "https://") {
        split_url_origin(&origin["https://".len()..], UrlScheme::Https)?
    } else if starts_with_ascii_case(origin, "ssh://") {
        split_url_origin(&origin["ssh://".len()..], UrlScheme::Ssh)?
    } else {
        split_scp_origin(origin)?
    };
    if !matches!(
        host.to_ascii_lowercase().as_str(),
        "github.com" | "cnb.cool"
    ) {
        return None;
    }
    normalize_repo_path(path)
}

#[derive(Debug, Clone, Copy)]
enum UrlScheme {
    Https,
    Ssh,
}

fn starts_with_ascii_case(value: &str, prefix: &str) -> bool {
    value
        .get(..prefix.len())
        .is_some_and(|candidate| candidate.eq_ignore_ascii_case(prefix))
}

fn split_url_origin(origin: &str, scheme: UrlScheme) -> Option<(&str, &str)> {
    let (authority, path) = origin.split_once('/')?;
    if authority.is_empty() || path.is_empty() {
        return None;
    }
    let host_port = authority
        .rsplit_once('@')
        .map_or(authority, |(_, host)| host);
    let host = match host_port.rsplit_once(':') {
        Some((host, port))
            if !host.is_empty()
                && !port.is_empty()
                && port.bytes().all(|byte| byte.is_ascii_digit())
                && (matches!(scheme, UrlScheme::Ssh) || port == "443") =>
        {
            host
        }
        Some(_) => return None,
        None => host_port,
    };
    (!host.is_empty()).then_some((host, path))
}

fn split_scp_origin(origin: &str) -> Option<(&str, &str)> {
    let (authority, path) = origin.split_once(':')?;
    let (_, host) = authority.rsplit_once('@')?;
    if host.is_empty() || path.is_empty() {
        return None;
    }
    Some((host, path))
}

fn normalize_repo_path(path: &str) -> Option<String> {
    if path.chars().any(|ch| matches!(ch, '?' | '#' | '\\')) {
        return None;
    }
    let path = path.trim_matches('/');
    let path = path.strip_suffix(".git").unwrap_or(path);
    let mut parts = path.split('/');
    let namespace = parts.next()?;
    let repository = parts.next()?;
    if parts.next().is_some()
        || !valid_repo_component(namespace)
        || !valid_repo_component(repository)
    {
        return None;
    }
    Some(format!("{namespace}/{repository}"))
}

fn valid_repo_component(value: &str) -> bool {
    !value.is_empty()
        && value.len() <= 255
        && !matches!(value, "." | "..")
        && value
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'.' | b'_' | b'-'))
}

// ---------------------------------------------------------------------------
// Session control adapter (FEAT-024 D4/D5)
//
// Sole host owner of concrete control machinery for the seven control commands:
// relay snapshot reads (goal/plan/work/todo/compact-template), rename/title/color
// persistence (sanitization, checkpoint recovery, live synchronization, save,
// publication, redraw), resume routing/imports, remote-control state and the
// synchronous single-attempt browser launch, and hosted-work Git target
// resolution. Every delegate reproduces the baseline check/mutation order
// exactly (transition gate before resume I/O, save before publication,
// browser launch without retry/deferral) and returns portable
// projections/receipts or the exact host-error text the baseline surfaces.
// No `SessionManager`, saved-session/container type, `SessionPickerView`,
// remote-control service, Git wrapper, configuration, model/history type,
// lock, or host callback crosses the facet.
// ---------------------------------------------------------------------------
pub(crate) struct SessionControlAdapter<'a> {
    host: SharedCommandHost<'a>,
}

impl CommandSessionControlContext for SessionControlAdapter<'_> {
    fn transition_blocked(&self) -> bool {
        self.host.app.borrow().session_transition_blocked()
    }

    fn transition_blockers(&self) -> Vec<String> {
        self.host.app.borrow().session_transition_blockers()
    }

    fn relay_projection(&self) -> RelayProjection {
        let app = self.host.app.borrow();
        let plan = match app.plan_state.try_lock() {
            Ok(plan) => {
                let snapshot = plan.snapshot();
                if snapshot.is_empty() {
                    PlanProjection::Absent
                } else {
                    PlanProjection::Sections(plan_snapshot_to_sections(&snapshot))
                }
            }
            Err(_) => PlanProjection::Busy,
        };
        let todos = match app.work_state_snapshot() {
            Ok(Some(state)) => {
                match codewhale_engine::todo_snapshot::todo_snapshot_body(&state.todos) {
                    Some(body) => TodoProjection::Body(body),
                    None => TodoProjection::Absent,
                }
            }
            Ok(None) => TodoProjection::Absent,
            Err(_) => TodoProjection::Unavailable,
        };
        RelayProjection {
            compact_template: codewhale_engine::prompts::COMPACT_TEMPLATE.to_string(),
            handoff_path: codewhale_engine::prompts::HANDOFF_RELATIVE_PATH.to_string(),
            workspace: app.workspace.display().to_string(),
            mode: app.mode.label().to_string(),
            model: app.model_display_label(),
            goal_objective: app.goal.objective.clone(),
            goal_token_budget: app.goal.token_budget,
            todos,
            plan,
        }
    }

    fn open_resume_picker(&mut self) {
        let mut app = self.host.app.borrow_mut();
        let picker =
            crate::tui::session_picker::SessionPickerView::new(&app.workspace, app.ui_locale)
                .with_current_session(app.current_session_id.as_deref());
        app.view_stack.push(picker);
    }

    fn resolve_resume_source(&mut self, raw: &str) -> Result<ResumeSource, String> {
        let workspace = self.host.app.borrow().workspace.clone();
        let raw_owned = raw.to_string();
        match run_owner_blocking(move || probe_resume_source(&raw_owned, &workspace))? {
            ResumeProbe::File(path) => Ok(ResumeSource::File(path)),
            ResumeProbe::Session {
                load_path,
                truncated_id,
                title,
            } => Ok(ResumeSource::Session {
                load_path,
                truncated_id,
                title,
            }),
            ResumeProbe::Container(container) => {
                let mut app = self.host.app.borrow_mut();
                import_session_container(&mut app, container).map(ResumeSource::Imported)
            }
            ResumeProbe::NotFound { error } => Ok(ResumeSource::NotFound {
                raw: raw.to_string(),
                error,
            }),
        }
    }

    fn import_session_file(&mut self, path: PathBuf) -> Result<ResumeImportReceipt, String> {
        let mut app = self.host.app.borrow_mut();
        import_foreign_file(&mut app, &path)
    }

    fn sanitize_session_title(&self, raw_title: &str) -> String {
        codewhale_engine::session_manager::sanitize_session_title(raw_title)
    }

    fn rename_session(&mut self, new_title: &str) -> Result<SessionTitleReceipt, String> {
        let mut app = self.host.app.borrow_mut();
        let session_id = match &app.current_session_id {
            Some(id) => id.clone(),
            None => {
                return Err(
                    "No active session. Send a message first to start a session.".to_string(),
                );
            }
        };
        let manager = match codewhale_engine::session_manager::SessionManager::default_location() {
            Ok(m) => m,
            Err(e) => return Err(format!("Could not open sessions directory: {e}")),
        };

        crate::tui::persistence_actor::flush_before_transition()?;
        let control_owner = codewhale_engine::session_manager::SessionWriteOwner::control();
        let control_source = app
            .session_write_receipt
            .as_ref()
            .map(|source| source.capture(control_owner.clone()))
            .transpose()
            .map_err(|error| error.to_string())?;
        let mut session = crate::tui::ui::build_session_snapshot(&mut app, &manager)?;
        if let Some(source) = control_source {
            session.write_receipt = Some(source);
        } else if session.write_receipt.is_some() {
            session
                .capture_publication(control_owner)
                .map_err(|error| error.to_string())?;
        }

        session.make_storage_compatible();
        session = codewhale_engine::session_manager::update_session(
            session,
            &app.api_messages,
            u64::from(app.session.total_tokens),
            app.system_prompt.as_ref(),
        );
        session.work_state = match app.work_state_snapshot() {
            Ok(state) => state,
            Err(err) => {
                return Err(format!(
                    "Could not snapshot Work state before rename: {err}"
                ));
            }
        };
        session.context_references = app.session_context_references.clone();
        session.artifacts = app.session_artifacts.clone();
        session.last_auto_route = app.auto_route_for_persistence();
        session.metadata.model = app.model_selection_for_persistence();
        session
            .metadata
            .set_model_provider_route(app.api_provider.as_str(), app.provider_id_for_persistence());
        session.metadata.workspace.clone_from(&app.workspace);
        session.metadata.mode = Some(app.mode.as_setting().to_string());
        app.sync_cost_to_metadata(&mut session.metadata);
        session.metadata.title = new_title.to_string();
        session.metadata.title_is_custom = true;

        let (mut session, publication) = run_owner_blocking(move || {
            let publication = manager
                .publish_session(&session)
                .map_err(|e| format!("Could not save session: {e}"))?;
            Ok((session, publication))
        })?;
        session.adopt_publication(&publication);
        app.session_write_receipt = session.write_receipt.clone();
        app.current_session_metadata = Some(session.metadata.clone());
        app.session_title = Some(new_title.to_string());
        match app.publish_saved_work_state(Some(&session_id), session.work_state.as_ref()) {
            Ok(crate::tui::app::WorkProjectionPublish::PendingNewerUpdate) => {
                app.surface_work_projection_pending();
            }
            Ok(_) => {}
            Err(err) => {
                return Err(format!(
                    "Session renamed, but Work views were not published: {err}"
                ));
            }
        }
        Ok(SessionTitleReceipt {
            title: new_title.to_string(),
        })
    }

    fn title_report(&self) -> TitleReport {
        let app = self.host.app.borrow();
        let source = if app.window_title.is_some() {
            TitleSource::Session
        } else if app.title_default.is_some() {
            TitleSource::ConfigDefault
        } else {
            TitleSource::None
        };
        TitleReport {
            effective: app.window_title_prefix().unwrap_or("unset").to_string(),
            source,
        }
    }

    fn set_window_title(&mut self, title: String) -> Result<(), String> {
        let mut app = self.host.app.borrow_mut();
        persist_window_title(&mut app, Some(title))
    }

    fn clear_window_title(&mut self) -> Result<(), String> {
        let mut app = self.host.app.borrow_mut();
        persist_window_title(&mut app, None)
    }

    fn composer_color(&self) -> Option<String> {
        self.host.app.borrow().composer_color.clone()
    }

    fn set_composer_color(&mut self, color: Option<String>) -> Result<(), String> {
        let mut app = self.host.app.borrow_mut();
        persist_composer_color(&mut app, color)
    }

    fn remote_status(&self) -> String {
        self.host.app.borrow().remote_control.status_line()
    }

    fn remote_link(&self) -> Option<RemoteLink> {
        let app = self.host.app.borrow();
        let url = app.remote_control.run_url()?.to_string();
        Some(RemoteLink {
            computer_url: app.remote_control.computer_url().map(str::to_string),
            url,
        })
    }

    fn remote_browser_open(&self) -> RemoteOpenOutcome {
        let app = self.host.app.borrow();
        let Some(url) = app.remote_control.run_url().map(str::to_string) else {
            return RemoteOpenOutcome::NoLink;
        };
        // Synchronous single attempt through the authoritative URL-opening
        // helper; never retried and never deferred to an external-URL action.
        let launched = codewhale_runtime::browser::open_url(&url).is_ok();
        map_browser_open_result(url, launched)
    }

    fn remote_start_info(&self) -> RemoteStartInfo {
        let app = self.host.app.borrow();
        RemoteStartInfo {
            connecting: app.is_loading || app.dispatch_in_flight,
        }
    }

    fn remote_stop_refusal(&self) -> Option<String> {
        self.host.app.borrow().remote_control.stop_refusal().clone()
    }

    fn resolve_hosted_work_target(&self) -> Option<HostedWorkTarget> {
        let workspace = self.host.app.borrow().workspace.clone();
        let target = run_owner_blocking(move || Ok(resolve_target(&workspace)))
            .ok()
            .flatten()?;
        let url = hosted_work_url(&target.repo, &target.branch);
        Some(HostedWorkTarget {
            url,
            repo: target.repo,
            branch: target.branch,
        })
    }
}

/// Persist an already sanitized window title through the baseline host path.
/// Manager resolution intentionally precedes active-session lookup, matching
/// the original `/title` error precedence for both set and clear operations.
fn persist_window_title(app: &mut App, title: Option<String>) -> Result<(), String> {
    persist_session_display(
        app,
        "title",
        "Window title",
        |session| session.window_title.clone_from(&title),
        |app| app.window_title = title.clone(),
    )
}

fn persist_composer_color(app: &mut App, color: Option<String>) -> Result<(), String> {
    persist_session_display(
        app,
        "composer color",
        "Composer color",
        |session| session.composer_color.clone_from(&color),
        |app| app.composer_color = color.clone(),
    )
}

pub(crate) fn persist_fleet_coordination_mode(app: &mut App, enabled: bool) {
    if app.current_session_id.is_none() {
        app.fleet_coordination_mode = enabled;
        return;
    }
    if persist_session_display(
        app,
        "fleet coordination mode",
        "Fleet coordination mode",
        |session| session.fleet_coordination_mode = enabled,
        |app| app.fleet_coordination_mode = enabled,
    )
    .is_err()
    {
        app.fleet_coordination_mode = enabled;
    }
}

fn persist_session_display(
    app: &mut App,
    setting: &str,
    saved: &str,
    stage: impl FnOnce(&mut codewhale_engine::session_manager::SavedSession),
    commit: impl FnOnce(&mut App),
) -> Result<(), String> {
    let manager = match codewhale_engine::session_manager::SessionManager::default_location() {
        Ok(manager) => manager,
        Err(error) => return Err(format!("Could not open sessions directory: {error}")),
    };
    let session_id = match &app.current_session_id {
        Some(id) => id.clone(),
        None => {
            return Err("No active session. Send a message first to start a session.".to_string());
        }
    };
    crate::tui::persistence_actor::flush_before_transition()?;
    let control_owner = codewhale_engine::session_manager::SessionWriteOwner::control();
    let control_source = app
        .session_write_receipt
        .as_ref()
        .map(|source| source.capture(control_owner.clone()))
        .transpose()
        .map_err(|error| error.to_string())?;
    let mut session = crate::tui::ui::build_session_snapshot(app, &manager)?;
    if let Some(source) = control_source {
        session.write_receipt = Some(source);
    } else if session.write_receipt.is_some() {
        session
            .capture_publication(control_owner)
            .map_err(|error| error.to_string())?;
    }

    session.make_storage_compatible();
    session = codewhale_engine::session_manager::update_session(
        session,
        &app.api_messages,
        u64::from(app.session.total_tokens),
        app.system_prompt.as_ref(),
    );
    session.work_state = match app.work_state_snapshot() {
        Ok(state) => state,
        Err(error) => {
            return Err(format!(
                "Could not snapshot Work state before setting {setting}: {error}"
            ));
        }
    };
    session.context_references = app.session_context_references.clone();
    session.artifacts = app.session_artifacts.clone();
    session.last_auto_route = app.auto_route_for_persistence();
    session.metadata.model = app.model_selection_for_persistence();
    session
        .metadata
        .set_model_provider_route(app.api_provider.as_str(), app.provider_id_for_persistence());
    session.metadata.workspace.clone_from(&app.workspace);
    session.metadata.mode = Some(app.mode.as_setting().to_string());
    app.sync_cost_to_metadata(&mut session.metadata);
    stage(&mut session);

    let (mut session, publication) = run_owner_blocking(move || {
        let publication = manager
            .publish_session_preserving_lifecycle(&session)
            .map_err(|error| format!("Could not save session: {error}"))?;
        Ok((session, publication))
    })?;
    session.adopt_publication(&publication);
    app.session_write_receipt = session.write_receipt.clone();
    app.current_session_metadata = Some(session.metadata.clone());
    commit(app);
    app.needs_redraw = true;
    match app.publish_saved_work_state(Some(&session_id), session.work_state.as_ref()) {
        Ok(crate::tui::app::WorkProjectionPublish::PendingNewerUpdate) => {
            app.surface_work_projection_pending();
        }
        Ok(_) => {}
        Err(error) => {
            return Err(format!(
                "{saved} saved, but Work views were not published: {error}"
            ));
        }
    }
    Ok(())
}

/// Map one synchronous browser-launch attempt to its portable outcome.
/// Split out so the delegate's success/failure branches are unit-provable
/// without spawning a real browser (utils tests cover the launcher itself).
fn map_browser_open_result(url: String, launched: bool) -> RemoteOpenOutcome {
    if launched {
        RemoteOpenOutcome::Opened { url }
    } else {
        RemoteOpenOutcome::LaunchFailed { url }
    }
}

fn plan_snapshot_to_sections(
    snapshot: &codewhale_engine::tools::plan::PlanSnapshot,
) -> PlanSections {
    PlanSections {
        title: snapshot.title.clone(),
        objective: snapshot.objective.clone(),
        context_summary: snapshot.context_summary.clone(),
        explanation: snapshot.explanation.clone(),
        sources_used: snapshot.sources_used.clone(),
        critical_files: snapshot.critical_files.clone(),
        constraints: snapshot.constraints.clone(),
        recommended_approach: snapshot.recommended_approach.clone(),
        verification_plan: snapshot.verification_plan.clone(),
        risks_and_unknowns: snapshot.risks_and_unknowns.clone(),
        handoff_packet: snapshot.handoff_packet.clone(),
        replan_if: snapshot.replan_if.clone(),
        items: snapshot
            .items
            .iter()
            .map(|item| PlanStep {
                status: match &item.status {
                    codewhale_engine::tools::plan::StepStatus::Pending => PlanStepStatus::Pending,
                    codewhale_engine::tools::plan::StepStatus::InProgress => {
                        PlanStepStatus::InProgress
                    }
                    codewhale_engine::tools::plan::StepStatus::Completed => {
                        PlanStepStatus::Completed
                    }
                },
                text: item.step.clone(),
            })
            .collect(),
    }
}

/// `/resume <file>` import: read, parse a container or plain saved session,
/// and apply it atomically. Errors are the exact baseline text.
fn import_foreign_file(app: &mut App, path: &Path) -> Result<ResumeImportReceipt, String> {
    let read_path = path.to_path_buf();
    let container = run_owner_blocking(move || {
        let content = read_session_file_capped(&read_path)
            .map_err(|e| format!("failed to read import file {}: {e}", read_path.display()))?;
        if let Ok(container) =
            codewhale_runtime::session_tree::SessionImportContainer::from_json(&content)
        {
            return Ok(container);
        }
        if let Ok(foreign) =
            serde_json::from_str::<codewhale_engine::session_manager::SavedSession>(&content)
        {
            return Ok(foreign.export_container("foreign"));
        }
        Err(format!(
            "File {} is not a recognized session export",
            read_path.display()
        ))
    })?;
    import_session_container(app, container)
}

enum ResumeProbe {
    File(PathBuf),
    Session {
        load_path: Option<PathBuf>,
        truncated_id: String,
        title: String,
    },
    Container(codewhale_runtime::session_tree::SessionImportContainer),
    NotFound {
        error: String,
    },
}

fn probe_resume_source(raw: &str, workspace: &Path) -> Result<ResumeProbe, String> {
    let raw_path = PathBuf::from(raw);
    if raw_path.is_file() || (raw.ends_with(".json") && Path::new(raw).exists()) {
        return Ok(ResumeProbe::File(raw_path));
    }
    let ws_path = workspace.join(raw);
    if ws_path.is_file() {
        return Ok(ResumeProbe::File(ws_path));
    }
    let manager = codewhale_engine::session_manager::SessionManager::default_location()
        .map_err(|e| format!("could not open sessions directory: {e}"))?;
    match manager.load_session_snapshot(raw).or_else(|_| {
        manager
            .resolve_session_id_prefix(raw)
            .and_then(|id| manager.load_session_snapshot(&id))
    }) {
        Ok(sess) => {
            let path = manager
                .sessions_dir()
                .join(format!("{}.json", sess.metadata.id));
            Ok(ResumeProbe::Session {
                load_path: path.exists().then_some(path),
                truncated_id: codewhale_engine::session_manager::truncate_id(&sess.metadata.id)
                    .to_string(),
                title: sess.metadata.title,
            })
        }
        Err(e) => {
            if let Ok(container) =
                codewhale_runtime::session_tree::SessionImportContainer::from_json(raw)
            {
                Ok(ResumeProbe::Container(container))
            } else {
                Ok(ResumeProbe::NotFound {
                    error: e.to_string(),
                })
            }
        }
    }
}

/// Apply a parsed foreign container: persist, mutate the active session,
/// select it in a fresh picker, and return the portable receipt.
fn import_session_container(
    app: &mut App,
    container: codewhale_runtime::session_tree::SessionImportContainer,
) -> Result<ResumeImportReceipt, String> {
    let manager = match codewhale_engine::session_manager::SessionManager::default_location() {
        Ok(m) => m,
        Err(e) => return Err(format!("could not open sessions directory: {e}")),
    };
    let model = app.model.clone();
    let workspace = app.workspace.clone();
    let mut imported = match codewhale_engine::session_manager::SavedSession::import_foreign(
        container, workspace, model,
    ) {
        Ok(s) => s,
        Err(e) => return Err(format!("foreign import failed: {e}")),
    };
    // The import takes this window's model, so it takes this window's route
    // too. Left at the record default it named a different provider, and
    // opening the imported session sent its whole history there.
    let (provider, provider_id) = (
        app.provider_identity_for_persistence().to_string(),
        app.provider_id_for_persistence().map(str::to_string),
    );
    imported
        .metadata
        .set_model_provider_route(&provider, provider_id.as_deref());
    let new_id = imported.metadata.id.clone();
    let queue_transition = crate::tui::ui::prepare_offline_queue_transition(app, &new_id)?;
    imported.write_receipt = Some(
        manager
            .expect_absent_session(&new_id)
            .map_err(|error| error.to_string())?,
    );
    imported
        .capture_publication(codewhale_engine::session_manager::SessionWriteOwner::control())
        .map_err(|error| error.to_string())?;
    let (mut imported, publication) = run_owner_blocking(move || {
        let publication = manager
            .publish_session(&imported)
            .map_err(|error| format!("imported session could not be saved: {error}"))?;
        Ok((imported, publication))
    })?;
    imported.adopt_publication(&publication);
    crate::tui::ui::install_offline_queue_transition(app, queue_transition);
    app.set_current_session_id(Some(new_id.clone()));
    app.current_session_metadata = Some(imported.metadata.clone());
    app.window_title.clone_from(&imported.window_title);
    app.composer_color.clone_from(&imported.composer_color);
    app.fleet_coordination_mode = imported.fleet_coordination_mode && app.external_agent.is_none();
    app.restore_api_messages(imported.messages.clone(), &imported);
    let picker = crate::tui::session_picker::SessionPickerView::new_selecting(
        &app.workspace,
        app.ui_locale,
        &new_id,
    )
    .with_current_session(app.current_session_id.as_deref());
    app.view_stack.push(picker);
    Ok(ResumeImportReceipt {
        truncated_id: codewhale_engine::session_manager::truncate_id(&new_id).to_string(),
        entry_count: imported
            .journal
            .as_ref()
            .map(|journal| journal.entries.len())
            .unwrap_or(0),
        leaf_display: imported.leaf_id.as_deref().unwrap_or("(none)").to_string(),
        sync: SessionSyncPayload {
            session_id: Some(new_id.clone()),
            messages: app.api_messages.as_ref().clone(),
            system_prompt: app.system_prompt.clone(),
            model: app.model.clone(),
            workspace: app.workspace.clone(),
            mode: to_command_mode(app.mode),
            agent_preset: app.agent_preset(),
        },
    })
}

// ---------------------------------------------------------------------------
// Session export adapter (FEAT-025 D1/D2/D3/D5/D7/D8/D9)
//
// Sole host owner of concrete export machinery for `/export` and `/daochu`:
// metadata derivation, authoritative/visible-history projection, semantic
// restore-point projection, the shared `turn_handoff_markdown` renderer,
// clipboard mode/recovery/delivery, and protected destination resolution/
// writing. Every delegate reproduces the baseline order and returns portable
// data or the exact host-error text; no concrete `App`, clipboard, snapshot,
// history, filesystem, or turn-handoff type crosses the boundary. Hidden
// reasoning bodies, signatures, and inline/local image payloads are excluded
// while the projection is built (D9). The shared recovery writer and protected
// file services live in `commands::session_export_host` (outside the future
// portable group) so `/copy` and `/export` reuse one implementation (D5).
// ---------------------------------------------------------------------------
pub(crate) struct SessionExportAdapter<'a> {
    host: SharedCommandHost<'a>,
}

impl codewhale_command_contract::navigation::CommandResponseCopyContext
    for SessionExportAdapter<'_>
{
    fn copy_completed_response(
        &mut self,
    ) -> Option<codewhale_command_contract::navigation::ResponseCopyDelivery> {
        let content = self
            .host
            .app
            .borrow()
            .completed_assistant_output_receipt()?
            .to_owned();
        Some(
            codewhale_command_contract::navigation::ResponseCopyDelivery {
                requires_terminal_paste: self.clipboard_requires_terminal_paste(),
                recovery_path: self.write_recovery_copy(&content),
                clipboard_result: self.write_clipboard(&content),
            },
        )
    }

    fn show_copy_receipt(&mut self, message: &str, is_error: bool) {
        use crate::tui::app::{StatusToast, StatusToastLevel};
        let level = if is_error {
            StatusToastLevel::Error
        } else {
            StatusToastLevel::Info
        };
        self.host.app.borrow_mut().push_status_toast_record(
            StatusToast::new(message.to_owned(), level, Some(8_000)).for_command_receipt(),
        );
    }
}

impl CommandSessionExportContext for SessionExportAdapter<'_> {
    /// Conversation export projection: metadata, transcript, and restore-point
    /// state.
    ///
    /// Memory note (FEAT-025 audit, finding F3): the projection is an *owned*
    /// copy of the transcript, so peak use is roughly the live `api_messages`
    /// plus this projection for the duration of one render. That copy is
    /// structural, not an oversight: the facet must return owned data because
    /// `SharedCommandHost` hands out `App` through a `RefCell`, so no borrow can
    /// outlive this method, and a `dyn` facet cannot lend a projection tied to a
    /// temporary `Ref`. The baseline rendered straight from `App` and cloned one
    /// block at a time, so this is a deliberate D3 cost accepted for the
    /// capability boundary. Removing it needs a host proxy that can lend a
    /// borrowed projection (tracked with the FEAT-043/046 extraction work); it is
    /// not something this slice can fix locally.
    fn conversation_projection(&self) -> ConversationExportProjection {
        let (metadata, transcript, turn_outcomes, workspace) = {
            let app = self.host.app.borrow();
            (
                export_metadata(&app),
                project_transcript(&app),
                project_turn_outcomes(&app),
                app.workspace.clone(),
            )
        };
        let restore_points =
            match run_owner_blocking(move || Ok(project_restore_points(&workspace))) {
                Ok(points) => points,
                Err(reason) => RestorePointProjection::Unreadable { reason },
            };
        ConversationExportProjection {
            metadata,
            transcript,
            restore_points,
            turn_outcomes,
        }
    }

    fn turn_handoff_projection(&self) -> TurnHandoffProjection {
        let app = self.host.app.borrow();
        TurnHandoffProjection {
            markdown: crate::tui::ui::turn_handoff_markdown(&app),
            workspace_path: app.workspace.to_string_lossy().into_owned(),
        }
    }

    fn clipboard_requires_terminal_paste(&self) -> bool {
        self.host.app.borrow().clipboard.requires_terminal_paste()
    }

    fn write_recovery_copy(&self, markdown: &str) -> Option<PathBuf> {
        let markdown = markdown.to_string();
        run_owner_blocking(move || {
            Ok(crate::commands::session_export_host::write_last_copy(
                &markdown,
            ))
        })
        .ok()
        .flatten()
    }

    fn write_clipboard(&self, markdown: &str) -> Result<(), String> {
        self.host
            .app
            .borrow_mut()
            .clipboard
            .write_text(markdown)
            .map_err(|err| err.to_string())
    }

    fn resolve_export_path(&self, raw: &str) -> Result<PathBuf, String> {
        let workspace = self.host.app.borrow().workspace.clone();
        let raw = raw.to_string();
        run_owner_blocking(move || {
            crate::commands::session_export_host::resolve_export_path(&workspace, &raw)
        })
    }

    fn default_export_path(&self, file_name: &str) -> Result<PathBuf, String> {
        let file_name = file_name.to_string();
        run_owner_blocking(move || {
            crate::commands::session_export_host::default_export_path(&file_name)
        })
    }

    fn write_export_file(&self, path: &Path, contents: &[u8], force: bool) -> Result<(), String> {
        let path = path.to_path_buf();
        let contents = contents.to_vec();
        run_owner_blocking(move || {
            crate::commands::session_export_host::write_export_file(&path, &contents, force)
        })
    }
}

/// Maximum restore points listed in the export summary (baseline bound).
const RESTORE_POINT_SUMMARY_MAX: usize = 100;

/// Authoritative export metadata, reusing the baseline host derivations.
fn export_metadata(app: &App) -> ExportMetadata {
    let message_count = if app.api_messages.is_empty() {
        app.history.len()
    } else {
        app.api_messages.len()
    };
    let session_label = app
        .current_session_id
        .as_deref()
        .map(codewhale_engine::session_manager::truncate_id)
        .unwrap_or("unsaved")
        .to_string();
    let workspace_name = app
        .workspace
        .file_name()
        .and_then(|name| name.to_str())
        .unwrap_or("workspace")
        .to_string();
    let title = app
        .session_title
        .as_deref()
        .map(str::trim)
        .filter(|title| {
            !title.is_empty() && *title != codewhale_engine::session_manager::DEFAULT_SESSION_TITLE
        })
        .map(str::to_string);
    ExportMetadata {
        session_label,
        title,
        provider: app.provider_identity_for_persistence().to_string(),
        model: app.model_display_label(),
        mode: app.mode.display_name().to_string(),
        workspace_name,
        message_count,
        exported_at_unix: chrono::Utc::now().timestamp(),
    }
}

fn project_turn_outcomes(app: &App) -> Vec<ExportTurnOutcome> {
    app.session_turn_outcomes
        .iter()
        .filter(|outcome| {
            matches!(
                outcome.status,
                codewhale_engine::core::events::TurnOutcomeStatus::Failed
                    | codewhale_engine::core::events::TurnOutcomeStatus::Interrupted
            )
        })
        .map(|outcome| ExportTurnOutcome {
            status: match outcome.status {
                codewhale_engine::core::events::TurnOutcomeStatus::Failed => "failed".to_string(),
                codewhale_engine::core::events::TurnOutcomeStatus::Interrupted => {
                    "interrupted".to_string()
                }
                codewhale_engine::core::events::TurnOutcomeStatus::Completed => {
                    "completed".to_string()
                }
            },
            error: outcome.error.clone(),
            code: outcome.code.clone(),
            ended_at_unix: outcome.ended_at.timestamp(),
            after_message_count: outcome.after_message_count,
        })
        .collect()
}

/// Authoritative transcript when API messages exist, otherwise the visible
/// history fallback (D3 precedence).
fn project_transcript(app: &App) -> TranscriptProjection {
    if app.api_messages.is_empty() {
        TranscriptProjection::HistoryFallback(
            app.history.iter().map(project_history_cell).collect(),
        )
    } else {
        TranscriptProjection::Authoritative(app.api_messages.iter().map(project_message).collect())
    }
}

fn project_message(message: &Message) -> ExportMessage {
    let meta_index = codewhale_models::turn_classify::turn_metadata_text(message)
        .filter(|_| message.role == codewhale_models::Role::User)
        .map(|(index, _)| index);
    ExportMessage {
        role: message.role.as_str().to_string(),
        // Exact enum identity, not a string comparison: `Role::Unrecognized("user")`
        // must not be treated as a user turn (baseline parity, F6).
        is_user_role: message.role == codewhale_models::Role::User,
        blocks: message
            .content
            .iter()
            .enumerate()
            .filter(|(index, _)| Some(*index) != meta_index)
            .map(|(_, block)| project_block(block))
            .collect(),
        prompt_snippet: first_text_block(message)
            .and_then(codewhale_engine::core::turn::snapshot_label_prompt_snippet),
    }
}

fn first_text_block(message: &Message) -> Option<&str> {
    message.content.iter().find_map(|block| match block {
        ContentBlock::Text { text, .. } => Some(text.as_str()),
        _ => None,
    })
}

/// Project one content block; hidden payloads become typed omission markers
/// (D9) and never cross the boundary.
fn project_block(block: &ContentBlock) -> ExportBlock {
    match block {
        ContentBlock::Text { text, .. } => ExportBlock::Text { text: text.clone() },
        ContentBlock::ImageUrl { image_url } => {
            if image_url.url.starts_with("http://") || image_url.url.starts_with("https://") {
                ExportBlock::ImageReference {
                    url: image_url.url.clone(),
                }
            } else {
                ExportBlock::ImageOmitted
            }
        }
        ContentBlock::Thinking { .. } => ExportBlock::InternalReasoning,
        ContentBlock::ToolUse {
            id,
            name,
            input,
            caller,
            ..
        } => ExportBlock::ToolCall {
            id: id.clone(),
            name: name.clone(),
            caller: caller.as_ref().map(|caller| ToolCallerProjection {
                caller_type: caller.caller_type.clone(),
                tool_id: caller.tool_id.clone(),
            }),
            input: input.clone(),
        },
        ContentBlock::ToolResult {
            tool_use_id,
            content,
            is_error,
            content_blocks,
            ..
        } => ExportBlock::ToolResult {
            tool_use_id: tool_use_id.clone(),
            content: content.clone(),
            is_error: is_error.unwrap_or(false),
            structured: content_blocks.as_deref().map(|blocks| {
                serde_json::Value::Array(
                    codewhale_engine::image_attach::safe_tool_result_content_blocks(Some(blocks))
                        .unwrap_or_default(),
                )
            }),
        },
        ContentBlock::ServerToolUse {
            id, name, input, ..
        } => ExportBlock::ServerToolCall {
            id: id.clone(),
            name: name.clone(),
            input: input.clone(),
        },
        ContentBlock::ToolSearchToolResult {
            tool_use_id,
            content,
        }
        | ContentBlock::WebSearchToolResult {
            tool_use_id,
            content,
            ..
        } => ExportBlock::ToolSearchResult {
            tool_use_id: tool_use_id.clone(),
            content: content.clone(),
        },
        ContentBlock::CodeExecutionToolResult {
            tool_use_id,
            content,
        }
        | ContentBlock::WebFetchToolResult {
            tool_use_id,
            content,
            ..
        } => ExportBlock::CodeExecutionResult {
            tool_use_id: tool_use_id.clone(),
            content: content.clone(),
        },
        ContentBlock::WebSearchCall {
            id,
            kind,
            action,
            sources,
            page,
            ..
        } => ExportBlock::ServerToolCall {
            id: id.clone(),
            name: kind
                .clone()
                .unwrap_or_else(|| "web_search_call".to_string()),
            input: serde_json::json!({ "action": action, "sources": sources, "page": page }),
        },
        ContentBlock::ServerToolCalls { steps } => ExportBlock::ServerToolCall {
            id: String::new(),
            name: "server_tool_calls".to_string(),
            input: serde_json::Value::Array(steps.clone()),
        },
        ContentBlock::File { file_id } => ExportBlock::Text {
            text: format!("[file: {file_id}]"),
        },
    }
}

fn project_history_cell(cell: &HistoryCell) -> HistoryEntry {
    match cell {
        HistoryCell::User { content } | HistoryCell::Answer { content } => {
            HistoryEntry::Sanitized {
                role: "user".to_string(),
                body: content.clone(),
            }
        }
        HistoryCell::Assistant { content, .. } => HistoryEntry::Sanitized {
            role: "assistant".to_string(),
            body: content.clone(),
        },
        HistoryCell::System { .. } => HistoryEntry::Literal {
            role: "system".to_string(),
            body: "[internal context omitted]".to_string(),
        },
        HistoryCell::Error {
            message,
            severity,
            code,
        } => HistoryEntry::Sanitized {
            role: error_severity_role(*severity).to_string(),
            body: match crate::tui::history::display_error_code(message, code.as_deref()) {
                Some(code) => format!("[{code}] {message}"),
                None => message.clone(),
            },
        },
        HistoryCell::Thinking { .. } => HistoryEntry::Literal {
            role: "internal reasoning".to_string(),
            body: "[internal reasoning omitted]".to_string(),
        },
        HistoryCell::Tool(tool) => HistoryEntry::Sanitized {
            role: "tool".to_string(),
            body: flatten_history_lines(tool.lines(120)),
        },
        HistoryCell::SubAgent(subagent) => HistoryEntry::Sanitized {
            role: "sub-agent".to_string(),
            body: flatten_history_lines(subagent.lines(120)),
        },
        HistoryCell::Automation(cell) => HistoryEntry::Sanitized {
            role: "automation".to_string(),
            body: flatten_history_lines(cell.render(120)),
        },
        HistoryCell::ApprovalReceipt(cell) => HistoryEntry::Sanitized {
            role: "approval".to_string(),
            body: cell.plain_summary(),
        },
        HistoryCell::ArchivedContext {
            level,
            range,
            summary,
            ..
        } => HistoryEntry::Sanitized {
            role: "archived context".to_string(),
            body: format!("L{level} [{range}]: {summary}"),
        },
    }
}

fn error_severity_role(severity: codewhale_error_taxonomy::ErrorSeverity) -> &'static str {
    match severity {
        codewhale_error_taxonomy::ErrorSeverity::Info => "info",
        codewhale_error_taxonomy::ErrorSeverity::Warning => "warning",
        codewhale_error_taxonomy::ErrorSeverity::Error => "error",
        codewhale_error_taxonomy::ErrorSeverity::Critical => "critical error",
    }
}

/// Flatten host UI lines/spans to plain text, preserving the baseline width
/// and joining behavior (D3). UI rendering stays behind the adapter.
fn flatten_history_lines(lines: Vec<ratatui::text::Line<'static>>) -> String {
    lines
        .into_iter()
        .map(|line| {
            line.spans
                .into_iter()
                .map(|span| span.content.to_string())
                .collect::<String>()
        })
        .collect::<Vec<_>>()
        .join("\n")
}

/// Read the workspace snapshot repository read-only and project its state
/// (D8): only an existing repo is opened, never created.
fn project_restore_points(workspace: &Path) -> RestorePointProjection {
    match codewhale_snapshot::SnapshotRepo::open_existing(workspace) {
        Ok(None) => RestorePointProjection::None,
        Err(err) => RestorePointProjection::Unreadable {
            reason: err.to_string(),
        },
        Ok(Some(repo)) => match repo.list(RESTORE_POINT_SUMMARY_MAX) {
            Ok(snapshots) => RestorePointProjection::Recorded {
                snapshots: snapshots.iter().map(project_restore_snapshot).collect(),
            },
            Err(err) => RestorePointProjection::Unreadable {
                reason: err.to_string(),
            },
        },
    }
}

fn project_restore_snapshot(snapshot: &codewhale_snapshot::Snapshot) -> RestoreSnapshot {
    let parsed = codewhale_engine::core::turn::parse_snapshot_label(&snapshot.label);
    RestoreSnapshot {
        id: snapshot.id.as_str().to_string(),
        label: snapshot.label.clone(),
        timestamp_unix: snapshot.timestamp,
        kind: parsed.kind,
        sequence: parsed.seq,
        prompt_snippet: parsed.prompt_snippet,
    }
}

/// Session identity, messages, queue operations, and token totals.
pub(crate) struct SessionAdapter<'a> {
    host: SharedCommandHost<'a>,
}

impl CommandSessionContext for SessionAdapter<'_> {
    fn session_id(&self) -> Option<String> {
        self.host.app.borrow().current_session_id.clone()
    }

    fn api_messages(&self) -> Vec<Message> {
        self.host.app.borrow().api_messages.as_ref().clone()
    }

    fn add_message(&mut self, message: Message) {
        self.host.app.borrow_mut().push_api_message(message);
    }

    fn queued_message_count(&self) -> usize {
        self.host.app.borrow().queued_message_count()
    }

    fn remove_queued_message(&mut self, index: usize) -> Result<(), String> {
        self.host
            .app
            .borrow_mut()
            .remove_queued_message(index)
            .map(|_| ())
            .ok_or_else(|| format!("queued message index {index} out of bounds"))
    }

    fn total_tokens(&self) -> u64 {
        u64::from(self.host.app.borrow().session.total_tokens)
    }
}

/// Model selection, provider identity, effort, and fallback chain.
pub(crate) struct ModelAdapter<'a> {
    host: SharedCommandHost<'a>,
}

impl CommandModelContext for ModelAdapter<'_> {
    fn current_model(&self) -> String {
        self.host.app.borrow().model.clone()
    }

    fn auto_model(&self) -> bool {
        self.host.app.borrow().auto_model
    }

    fn set_model_selection(&mut self, model: String, provider: Option<CommandProviderId>) {
        let mut app = self.host.app.borrow_mut();
        let admission = (|| {
            let config = self.host.config.ok_or_else(|| {
                "The model command has no active provider configuration.".to_string()
            })?;
            let identity = match provider {
                Some(provider) => {
                    let identity = config.resolve_provider_identity(&provider.0)?;
                    if identity.key.as_str() != provider.0 {
                        return Err(
                            "The model command must name the exact admitted provider route."
                                .to_string(),
                        );
                    }
                    identity
                }
                None => app.admitted_provider_identity()?.clone(),
            };
            config.verify_provider_identity(&identity)?;
            Ok(identity)
        })();
        let identity = match admission {
            Ok(identity) => identity,
            Err(reason) => {
                app.push_status_toast(
                    reason,
                    crate::tui::app::StatusToastLevel::Error,
                    Some(8_000),
                );
                return;
            }
        };
        app.set_provider_identity_record(identity);
        app.set_model_selection(model);
    }

    fn provider_identity(&self) -> Option<CommandProviderId> {
        let app = self.host.app.borrow();
        let identity = app.provider_identity_for_persistence();
        (!identity.trim().is_empty()).then(|| to_provider_id(identity))
    }

    fn fallback_chain(&self) -> Vec<CommandProviderId> {
        self.host
            .app
            .borrow()
            .fallback_chain_entries()
            .into_iter()
            .map(|(_, provider, _)| to_provider_id(provider.as_str()))
            .collect()
    }
}

/// Cost display and accounting operations delegated to App's cost authority.
pub(crate) struct CostAdapter<'a> {
    host: SharedCommandHost<'a>,
}

fn command_cost_estimate(
    amount: f64,
    currency: CommandCurrency,
) -> codewhale_engine::pricing::CostEstimate {
    match currency {
        CommandCurrency::Usd => codewhale_engine::pricing::CostEstimate {
            usd: amount,
            cny: 0.0,
        },
        CommandCurrency::Cny => codewhale_engine::pricing::CostEstimate {
            usd: 0.0,
            cny: amount,
        },
    }
}

impl CommandCostContext for CostAdapter<'_> {
    fn display_currency(&self) -> CommandCurrency {
        let app = self.host.app.borrow();
        to_command_currency(app.cost_display_currency(app.cost_currency))
    }

    fn session_cost_for_currency(&self, currency: CommandCurrency) -> f64 {
        self.host
            .app
            .borrow()
            .session_cost_for_currency(from_command_currency(currency))
    }

    fn subagent_cost_for_currency(&self, currency: CommandCurrency) -> f64 {
        self.host
            .app
            .borrow()
            .subagent_cost_for_currency(from_command_currency(currency))
    }

    fn accrue_cost_estimate(&mut self, amount: f64, currency: CommandCurrency) {
        self.host
            .app
            .borrow_mut()
            .accrue_session_cost_estimate(command_cost_estimate(amount, currency));
    }

    fn record_turn_cost(
        &mut self,
        amount: f64,
        currency: CommandCurrency,
        route_receipt: Option<String>,
    ) {
        let mut app = self.host.app.borrow_mut();
        app.accrue_session_cost_estimate(command_cost_estimate(amount, currency));
        if let Some(receipt) = route_receipt {
            app.record_turn_cost_route_receipt(receipt);
        }
    }
}

/// Operating mode, approval posture, shell access, and policy lock.
pub(crate) struct ModePolicyAdapter<'a> {
    host: SharedCommandHost<'a>,
}

impl CommandModePolicyContext for ModePolicyAdapter<'_> {
    fn mode(&self) -> CommandMode {
        to_command_mode(self.host.app.borrow().mode)
    }

    fn set_mode(&mut self, mode: CommandMode) {
        self.host.app.borrow_mut().set_mode(from_command_mode(mode));
    }

    fn approval_mode(&self) -> CommandApprovalMode {
        to_command_approval(self.host.app.borrow().approval_mode)
    }

    fn allow_shell(&self) -> bool {
        self.host.app.borrow().allow_shell
    }

    fn set_shell_access(&mut self, allow: bool) {
        self.host.app.borrow_mut().set_agent_shell_access(allow);
    }

    fn policy_locked(&self) -> bool {
        self.host.app.borrow().approval_policy_locked()
    }

    fn select_mode(
        &mut self,
        mode: CommandMode,
    ) -> codewhale_command_contract::facets::CommandModeSelection {
        use codewhale_command_contract::facets::CommandModeSelection;
        match self
            .host
            .app
            .borrow_mut()
            .select_mode(from_command_mode(mode))
        {
            crate::tui::app::SettingSelection::Changed => CommandModeSelection::Changed,
            crate::tui::app::SettingSelection::PersistedSame => CommandModeSelection::PersistedSame,
            crate::tui::app::SettingSelection::Refused => CommandModeSelection::Refused,
        }
    }

    fn mode_startup_default_receipt(&self, mode: CommandMode) -> String {
        self.host
            .app
            .borrow()
            .mode_startup_default_receipt(from_command_mode(mode))
    }

    fn setting_locked_mode_message(&self) -> String {
        self.host
            .app
            .borrow()
            .setting_locked_message(MessageId::SettingSubjectMode)
    }

    fn mode_label(&self, mode: CommandMode) -> String {
        use crate::tui::app::AppModeUi;
        let locale = self.host.app.borrow().ui_locale;
        from_command_mode(mode)
            .display_name_localized(locale)
            .to_string()
    }
}

/// Read access to the effective system prompt.
pub(crate) struct SystemPromptAdapter<'a> {
    host: SharedCommandHost<'a>,
}

impl CommandSystemPromptContext for SystemPromptAdapter<'_> {
    fn system_prompt(&self) -> Option<SystemPrompt> {
        self.host.app.borrow().system_prompt.clone()
    }
}

/// Active skill identity and authoritative skill-cache refresh.
pub(crate) struct SkillsAdapter<'a> {
    host: SharedCommandHost<'a>,
}

impl CommandSkillsContext for SkillsAdapter<'_> {
    fn active_skill(&self) -> Option<String> {
        self.host.app.borrow().active_skill.clone()
    }

    fn active_skill_provenance(&self) -> Option<String> {
        self.host
            .app
            .borrow()
            .active_skill_provenance
            .as_ref()
            .map(|provenance| provenance.authority().plugin_name.clone())
    }

    fn refresh_skill_cache(&mut self) {
        self.host.app.borrow_mut().refresh_skill_cache();
    }
}

/// Workspace observations and confined anchor operations.
pub(crate) struct WorkspaceAdapter<'a> {
    host: SharedCommandHost<'a>,
}

impl CommandWorkspaceContext for WorkspaceAdapter<'_> {
    fn workspace(&self) -> PathBuf {
        self.host.app.borrow().workspace.clone()
    }

    fn effective_home_dir(&self) -> Option<PathBuf> {
        codewhale_paths::user_home()
    }

    fn inspect_workspace_target(
        &self,
        candidate: &Path,
    ) -> codewhale_command_contract::navigation::WorkspaceTarget {
        use codewhale_command_contract::navigation::WorkspaceTarget;
        match candidate.metadata() {
            Ok(metadata) if metadata.is_file() => WorkspaceTarget::File,
            Ok(metadata) if metadata.is_dir() => WorkspaceTarget::Directory {
                canonical_or_candidate: candidate
                    .canonicalize()
                    .unwrap_or_else(|_| candidate.to_owned()),
            },
            Ok(_) => WorkspaceTarget::NotDirectory,
            Err(_) => WorkspaceTarget::Missing,
        }
    }

    fn read_anchor_document(&self) -> Result<Option<String>, String> {
        core_navigation::read_anchor_document(&self.workspace())
    }

    fn append_anchor_bytes(
        &mut self,
        parts: &[&[u8]],
    ) -> Result<PathBuf, codewhale_command_contract::navigation::AnchorWriteError> {
        core_navigation::append_anchor_bytes(&self.workspace(), parts)
    }

    fn replace_anchor_document(&mut self, bytes: &[u8]) -> Result<(), String> {
        core_navigation::replace_anchor_document(&self.workspace(), bytes)
    }

    fn work_state_snapshot(&self) -> Result<Option<String>, String> {
        self.host.app.borrow().work_state_snapshot().map(|state| {
            state
                .and_then(|state| codewhale_engine::todo_snapshot::todo_snapshot_body(&state.todos))
        })
    }

    fn operation_digest(&mut self) -> Result<String, String> {
        let app = self.host.app.borrow();
        let Some(work) = app.runtime_services.work.as_ref() else {
            return Ok("No active operations or to-do items.".to_string());
        };
        match work.capture(app.current_session_id.as_deref()) {
            Ok(snapshot) => Ok(codewhale_engine::work_graph::format_operation_digest(
                snapshot.as_ref(),
            )),
            Err(error) => Err(format!(
                "Operation digest is temporarily unavailable: {error}"
            )),
        }
    }
}

/// Stable-key translation adapter (FEAT-018 D3).
///
/// Maps stable snake_case utility message keys to the current catalog and
/// preserves the existing English fallback for intentionally incomplete locale
/// packs. Unknown keys and invalid replacement contracts fail safely; a raw
/// lookup key is never exposed.
pub(crate) struct PresentationAdapter<'a> {
    host: SharedCommandHost<'a>,
}

/// Resolve one stable key to the current catalog id, in the order every host
/// adapter must use. Kept in one place so the terminal host and the remote
/// snapshot-backed adapter cannot answer the same key differently.
pub(crate) fn resolve_message_id(key: &str) -> Option<MessageId> {
    key_to_utility_message_id(key)
        .or_else(|| key_to_project_message_id(key))
        .or_else(|| key_to_plugin_message_id(key))
        .or_else(|| key_to_session_message_id(key))
        .or_else(|| codewhale_engine::diagnostics_messages::resolve(key))
        .or_else(|| config_policy_messages::resolve(key))
        .or_else(|| config_messages::resolve(key))
        .or_else(|| core_navigation::resolve_message(key))
        .or_else(|| core_policy::resolve_message(key))
}

impl CommandPresentationContext for PresentationAdapter<'_> {
    fn translate(&self, key: &str, replacements: &[(&str, &str)]) -> Result<String, String> {
        let Some(message_id) = resolve_message_id(key) else {
            return Err("unknown translation key".to_string());
        };
        let locale = self.host.app.borrow().ui_locale;
        let template = tr(locale, message_id);
        apply_named_replacements(&template, replacements)
            .ok_or_else(|| "invalid translation replacement contract".to_string())
    }

    fn language_name(&self) -> &'static str {
        self.host.app.borrow().ui_locale.translation_target_name()
    }
}

/// Resolve session-control and structural-copy runtime keys to the current
/// catalog. Other session commands retain metadata-only localization.
pub(crate) fn key_to_session_message_id(key: &str) -> Option<MessageId> {
    Some(match key {
        "cmd_structcopy_kind_turn" => MessageId::CmdStructcopyKindTurn,
        "cmd_structcopy_kind_tool" => MessageId::CmdStructcopyKindTool,
        "cmd_structcopy_kind_plan" => MessageId::CmdStructcopyKindPlan,
        "cmd_structcopy_kind_workflow" => MessageId::CmdStructcopyKindWorkflow,
        "cmd_structcopy_usage_error" => MessageId::CmdStructcopyUsageError,
        "cmd_structcopy_unavailable" => MessageId::CmdStructcopyUnavailable,
        "cmd_structcopy_busy" => MessageId::CmdStructcopyBusy,
        "cmd_structcopy_prepare_failed" => MessageId::CmdStructcopyPrepareFailed,
        "cmd_structcopy_receipt_too_large" => MessageId::CmdStructcopyReceiptTooLarge,
        "cmd_structcopy_clipboard_queued" => MessageId::CmdStructcopyClipboardQueued,
        "cmd_structcopy_clipboard_accepted" => MessageId::CmdStructcopyClipboardAccepted,
        "cmd_structcopy_clipboard_failed" => MessageId::CmdStructcopyClipboardFailed,
        "cmd_remote_env_overview" => MessageId::CmdRemoteEnvOverview,
        "cmd_remote_env_opening" => MessageId::CmdRemoteEnvOpening,
        "cmd_remote_env_unavailable" => MessageId::CmdRemoteEnvUnavailable,
        "cmd_remote_env_source_custody_policy" => MessageId::CmdRemoteEnvSourceCustodyPolicy,
        "cmd_remote_env_browser_label" => MessageId::CmdRemoteEnvBrowserLabel,
        "cmd_color_set" => MessageId::CmdColorSet,
        "cmd_color_reset" => MessageId::CmdColorReset,
        "cmd_color_unknown" => MessageId::CmdColorUnknown,
        _ => return None,
    })
}

/// Resolve a stable plugin message key to the current catalog id (FEAT-020 D5).
///
/// Every plugin-group catalog message uses a stable snake_case key; the TUI
/// adapter maps it to the current `MessageId` value and preserves the
/// authoritative English fallback. Unknown keys fail safely.
pub(crate) fn key_to_plugin_message_id(key: &str) -> Option<MessageId> {
    Some(match key {
        "cmd_plugin_action_failed" => MessageId::CmdPluginActionFailed,
        "cmd_plugin_audit_agent_process_note" => MessageId::CmdPluginAuditAgentProcessNote,
        "cmd_plugin_audit_approved_date" => MessageId::CmdPluginAuditApprovedDate,
        "cmd_plugin_audit_reach_here" => MessageId::CmdPluginAuditReachHere,
        "cmd_plugin_audit_reach_only_in" => MessageId::CmdPluginAuditReachOnlyIn,
        "cmd_plugin_audit_service_can_use" => MessageId::CmdPluginAuditServiceCanUse,
        "cmd_plugin_audit_service_not_offered" => MessageId::CmdPluginAuditServiceNotOffered,
        "cmd_plugin_audit_service_withheld_many" => MessageId::CmdPluginAuditServiceWithheldMany,
        "cmd_plugin_audit_service_withheld_one" => MessageId::CmdPluginAuditServiceWithheldOne,
        "extensions_trust_not_reviewed" => MessageId::ExtensionsTrustNotReviewed,
        "cmd_plugin_bundle_detail" => MessageId::CmdPluginBundleDetail,
        "cmd_plugin_owner_report" => MessageId::CmdPluginOwnerReport,
        "cmd_plugin_owner_activating" => MessageId::CmdPluginOwnerActivating,
        "cmd_plugin_owner_active" => MessageId::CmdPluginOwnerActive,
        "cmd_plugin_owner_failed" => MessageId::CmdPluginOwnerFailed,
        "cmd_plugin_owner_faulted" => MessageId::CmdPluginOwnerFaulted,
        "cmd_plugin_owner_revoked" => MessageId::CmdPluginOwnerRevoked,
        "cmd_plugin_owner_inactive" => MessageId::CmdPluginOwnerInactive,
        "cmd_plugin_bundle_diagnostics_header" => MessageId::CmdPluginBundleDiagnosticsHeader,
        "cmd_plugin_bundle_list_header" => MessageId::CmdPluginBundleListHeader,
        "cmd_plugin_bundle_mutation_success" => MessageId::CmdPluginBundleMutationSuccess,
        "cmd_plugin_bundle_none_found" => MessageId::CmdPluginBundleNoneFound,
        "cmd_plugin_bundle_not_found" => MessageId::CmdPluginBundleNotFound,
        "cmd_plugin_bundle_reloaded" => MessageId::CmdPluginBundleReloaded,
        "cmd_plugin_bundle_usage" => MessageId::CmdPluginBundleUsage,
        "cmd_plugin_detail_description" => MessageId::CmdPluginDetailDescription,
        "cmd_plugin_detail_approval" => MessageId::CmdPluginDetailApproval,
        "cmd_plugin_detail_path" => MessageId::CmdPluginDetailPath,
        "cmd_plugin_detail_schema" => MessageId::CmdPluginDetailSchema,
        "cmd_plugin_legacy_list_header" => MessageId::CmdPluginLegacyListHeader,
        "cmd_plugin_none_found" => MessageId::CmdPluginNoneFound,
        "cmd_plugin_not_found" => MessageId::CmdPluginNotFound,
        "plugin_kimi_applicable" => MessageId::PluginKimiApplicable,
        "plugin_kimi_candidate_changed" => MessageId::PluginKimiCandidateChanged,
        "plugin_kimi_candidate_details" => MessageId::PluginKimiCandidateDetails,
        "plugin_kimi_candidate_missing" => MessageId::PluginKimiCandidateMissing,
        "plugin_kimi_candidate_summary" => MessageId::PluginKimiCandidateSummary,
        "plugin_kimi_directory_name_mismatch" => MessageId::PluginKimiDirectoryNameMismatch,
        "plugin_kimi_entry_canonicalize_failed" => MessageId::PluginKimiEntryCanonicalizeFailed,
        "plugin_kimi_entry_inspect_failed" => MessageId::PluginKimiEntryInspectFailed,
        "plugin_kimi_entry_limit" => MessageId::PluginKimiEntryLimit,
        "plugin_kimi_entry_links_refused" => MessageId::PluginKimiEntryLinksRefused,
        "plugin_kimi_entry_outside_root" => MessageId::PluginKimiEntryOutsideRoot,
        "plugin_kimi_entry_read_failed" => MessageId::PluginKimiEntryReadFailed,
        "plugin_kimi_hash_unavailable" => MessageId::PluginKimiHashUnavailable,
        "plugin_kimi_home_missing" => MessageId::PluginKimiHomeMissing,
        "plugin_kimi_inspection_footer" => MessageId::PluginKimiInspectionFooter,
        "plugin_kimi_license_unspecified" => MessageId::PluginKimiLicenseUnspecified,
        "plugin_kimi_managed_root_heading" => MessageId::PluginKimiManagedRootHeading,
        "plugin_kimi_manifest_invalid" => MessageId::PluginKimiManifestInvalid,
        "plugin_kimi_manifest_must_be_file" => MessageId::PluginKimiManifestMustBeFile,
        "plugin_kimi_manifest_unreadable" => MessageId::PluginKimiManifestUnreadable,
        "plugin_kimi_marketplace_gzip_tarball" => MessageId::PluginKimiMarketplaceGzipTarball,
        "kimi_zip_unsupported" => MessageId::PluginKimiMarketplaceZipUnsupported,
        "kimi_remote_archive_unsupported" => MessageId::PluginKimiMarketplaceRemoteUnsupported,
        "kimi_gzip_tarball_url" => MessageId::PluginKimiMarketplaceGzipTarball,
        "plugin_kimi_marketplace_remote_unsupported" => {
            MessageId::PluginKimiMarketplaceRemoteUnsupported
        }
        "plugin_kimi_marketplace_zip_unsupported" => MessageId::PluginKimiMarketplaceZipUnsupported,
        "plugin_kimi_mismatch_removed" => MessageId::PluginKimiMismatchRemoved,
        "plugin_kimi_mismatch_rollback_failed" => MessageId::PluginKimiMismatchRollbackFailed,
        "plugin_kimi_none_found" => MessageId::PluginKimiNoneFound,
        "plugin_kimi_not_applicable" => MessageId::PluginKimiNotApplicable,
        "plugin_kimi_rejected_heading" => MessageId::PluginKimiRejectedHeading,
        "plugin_kimi_rollback_destination_missing" => {
            MessageId::PluginKimiRollbackDestinationMissing
        }
        "plugin_kimi_root_canonicalize_failed" => MessageId::PluginKimiRootCanonicalizeFailed,
        "plugin_kimi_root_inspect_failed" => MessageId::PluginKimiRootInspectFailed,
        "plugin_kimi_root_list_failed" => MessageId::PluginKimiRootListFailed,
        "plugin_kimi_root_must_be_directory" => MessageId::PluginKimiRootMustBeDirectory,
        "plugin_kimi_usage" => MessageId::PluginKimiUsage,
        "plugin_kimi_user_plugin_directory" => MessageId::PluginKimiUserPluginDirectory,
        _ => return None,
    })
}

/// Resolve a stable utility message key to the current catalog id.
fn key_to_utility_message_id(key: &str) -> Option<MessageId> {
    Some(match key {
        "auto_receipt_on" => MessageId::AutoReceiptOn,
        "auto_receipt_plan_note" => MessageId::AutoReceiptPlanNote,
        "auto_receipt_broad_allows_paused" => MessageId::AutoReceiptBroadAllowsPaused,
        "automation_usage" => MessageId::AutomationUsage,
        "mcp_recommended_unknown_id" => MessageId::McpRecommendedUnknownId,
        "mcp_recommendations_heading" => MessageId::McpRecommendationsHeading,
        "mcp_recommendations_safety" => MessageId::McpRecommendationsSafety,
        "mcp_recommendation_github" => MessageId::McpRecommendationGithub,
        "mcp_recommendation_chrome" => MessageId::McpRecommendationChrome,
        "mcp_recommendation_playwright" => MessageId::McpRecommendationPlaywright,
        "mcp_recommendation_container_use" => MessageId::McpRecommendationContainerUse,
        _ => return None,
    })
}

/// Resolve a stable project message key to the current catalog id (FEAT-021 D5).
///
/// Only `/goal` uses runtime translations (`GoalControlAccepted`,
/// `GoalStatusIdleHint`); all four description keys resolve through the
/// metadata bridge (`key_to_message_id`) and do not require the presentation
/// facet.
pub(crate) fn key_to_project_message_id(key: &str) -> Option<MessageId> {
    Some(match key {
        "goal_control_accepted" => MessageId::GoalControlAccepted,
        "goal_status_idle_hint" => MessageId::GoalStatusIdleHint,
        _ => return None,
    })
}

pub(in crate::commands) use codewhale_engine::diagnostics_messages::apply_named_replacements;

/// Atomic composer/media adapter (FEAT-018 D4).
///
/// Performs media validation and composer insertion as one host operation by
/// delegating to the authoritative image-validation and attachment behavior.
pub(crate) struct MediaAdapter<'a> {
    host: SharedCommandHost<'a>,
}

impl CommandMediaContext for MediaAdapter<'_> {
    fn attach_media(&mut self, resolved_path: &Path) -> Result<MediaAttachmentReceipt, String> {
        let Ok(path) = resolved_path.canonicalize() else {
            return Err(format!("Attachment not found: {}", resolved_path.display()));
        };
        if !path.is_file() {
            return Err(format!("Attachment is not a file: {}", path.display()));
        }
        let Some(kind) = media_kind(&path) else {
            return Err(
                "Unsupported attachment type. /attach is for image/video paths; use @path for \
                 text files or directories."
                    .to_string(),
            );
        };
        if kind == "image"
            && let Err(error) = codewhale_engine::image_attach::attach_image_from_path(&path)
        {
            return Err(error.to_string());
        }
        let mut app = self.host.app.borrow_mut();
        app.insert_media_attachment(kind, &path, None);
        Ok(MediaAttachmentReceipt {
            kind: kind.to_string(),
            path,
        })
    }
}

/// Classify a media path by extension (image or video).
fn media_kind(path: &Path) -> Option<&'static str> {
    let ext = path.extension()?.to_str()?.to_ascii_lowercase();
    match ext.as_str() {
        "png" | "jpg" | "jpeg" | "gif" | "webp" | "bmp" | "tif" | "tiff" | "ppm" => Some("image"),
        "mp4" | "mov" | "m4v" | "webm" | "avi" | "mkv" => Some("video"),
        _ => None,
    }
}

/// Memory host-data adapter (FEAT-019 D1).
///
/// Derives the authoritative native store exactly like the legacy `/memory`
/// handler (`from_global_path` on the app memory path, falling back to a
/// `memory` root beside it) and converts every host value/error to a portable
/// contract value before it crosses the boundary. All methods are `&self` and
/// borrow `App` only for the duration of one call; workspace state is passed
/// per call and never retained by the facet (D8).
pub(crate) struct MemoryAdapter<'a> {
    host: SharedCommandHost<'a>,
}

/// Derive the authoritative native-memory store from the resolved user-memory
/// file path, mirroring the pre-migration `/memory` handler exactly.
fn native_store_from_memory_path(
    memory_path: &Path,
) -> codewhale_runtime::native_memory::NativeMemoryStore {
    codewhale_runtime::native_memory::NativeMemoryStore::from_memory_anchor(memory_path)
}

/// Convert a TUI-owned native hit into the portable contract hit. Only the
/// semantic fields the handler consumes for rendering cross the boundary (D2).
fn portable_hit(hit: codewhale_runtime::native_memory::MemoryHit) -> MemoryHit {
    MemoryHit {
        source: hit.source,
        line_start: hit.line_start,
        line_end: hit.line_end,
        text: hit.text,
    }
}

impl CommandMemoryContext for MemoryAdapter<'_> {
    fn memory_path(&self) -> PathBuf {
        self.host.app.borrow().memory_path.clone()
    }

    fn memory_enabled(&self) -> bool {
        self.host.app.borrow().use_memory
    }

    fn status(&self) -> Result<MemoryStatus, String> {
        let app = self.host.app.borrow();
        let store = native_store_from_memory_path(&app.memory_path);
        Ok(MemoryStatus {
            root: store.root().to_path_buf(),
            source: store.global_path(),
            index: store.index_path(),
        })
    }

    fn path(&self) -> Result<PathBuf, String> {
        let app = self.host.app.borrow();
        Ok(native_store_from_memory_path(&app.memory_path)
            .root()
            .to_path_buf())
    }

    fn workspace_id(&self, workspace: &Path) -> Result<String, String> {
        let workspace = workspace.to_path_buf();
        run_owner_blocking(move || {
            match codewhale_runtime::native_memory::NativeMemoryStore::workspace_id(&workspace) {
                Ok(Some(id)) => Ok(id),
                Ok(None) => {
                    Err("workspace memory requires a git repository with an origin".to_string())
                }
                Err(err) => Err(format!("failed to resolve workspace identity: {err}")),
            }
        })
    }

    fn search(
        &self,
        workspace: &Path,
        query: &str,
        limit: usize,
    ) -> Result<Vec<MemoryHit>, String> {
        let store = {
            let app = self.host.app.borrow();
            native_store_from_memory_path(&app.memory_path)
        };
        let workspace = workspace.to_path_buf();
        let query = query.to_string();
        run_owner_blocking(
            move || match store.search_for_workspace(&workspace, &query, limit) {
                Ok(hits) => Ok(hits.into_iter().map(portable_hit).collect()),
                Err(err) => Err(err.to_string()),
            },
        )
    }

    fn remember(
        &self,
        target: MemoryRememberTarget,
        note: &str,
    ) -> Result<MemoryRemembered, String> {
        let store = {
            let app = self.host.app.borrow();
            native_store_from_memory_path(&app.memory_path)
        };
        let (scope, workspace_id) = match target {
            MemoryRememberTarget::Global => {
                (codewhale_runtime::native_memory::MemoryScope::Global, None)
            }
            MemoryRememberTarget::Workspace { workspace_id } => (
                codewhale_runtime::native_memory::MemoryScope::Workspace,
                Some(workspace_id),
            ),
        };
        let note = note.to_string();
        run_owner_blocking(move || {
            match store.remember_reviewed(scope, workspace_id.as_deref(), &note) {
                Ok(hit) => Ok(MemoryRemembered {
                    source: hit.source,
                    line_start: hit.line_start,
                }),
                Err(err) => Err(err.to_string()),
            }
        })
    }

    fn import(&self) -> Result<MemoryImportOutcome, String> {
        let (store, legacy_path) = {
            let app = self.host.app.borrow();
            let store = native_store_from_memory_path(&app.memory_path);
            let legacy_path = store
                .root()
                .parent()
                .map(|parent| parent.join("memory.md"))
                .unwrap_or_else(|| app.memory_path.clone());
            (store, legacy_path)
        };
        run_owner_blocking(move || match store.import_legacy(&legacy_path) {
            Ok(true) => Ok(MemoryImportOutcome::Imported {
                destination: store.global_path(),
            }),
            Ok(false) => Ok(MemoryImportOutcome::Skipped),
            Err(err) => Err(err.to_string()),
        })
    }

    fn get(&self, workspace: &Path, id: i64) -> Result<MemoryGetOutcome, String> {
        let store = {
            let app = self.host.app.borrow();
            native_store_from_memory_path(&app.memory_path)
        };
        let workspace = workspace.to_path_buf();
        run_owner_blocking(move || match store.get_for_workspace(&workspace, id) {
            Ok(Some(hit)) => Ok(MemoryGetOutcome::Found(portable_hit(hit))),
            Ok(None) => Ok(MemoryGetOutcome::NotFound),
            Err(err) => Err(err.to_string()),
        })
    }

    fn export(&self) -> Result<MemoryExport, String> {
        let store = {
            let app = self.host.app.borrow();
            native_store_from_memory_path(&app.memory_path)
        };
        run_owner_blocking(move || match store.export() {
            Ok(content) => Ok(MemoryExport { content }),
            Err(err) => Err(err.to_string()),
        })
    }

    fn reindex(&self) -> Result<MemoryReindex, String> {
        let store = {
            let app = self.host.app.borrow();
            native_store_from_memory_path(&app.memory_path)
        };
        run_owner_blocking(move || match store.reindex() {
            Ok(entry_count) => Ok(MemoryReindex { entry_count }),
            Err(err) => Err(err.to_string()),
        })
    }

    fn delete(&self, scope: MemoryDeleteScope) -> Result<MemoryDelete, String> {
        let store = {
            let app = self.host.app.borrow();
            native_store_from_memory_path(&app.memory_path)
        };
        run_owner_blocking(move || {
            let result = match scope {
                MemoryDeleteScope::All => store.delete_all(None, None),
                MemoryDeleteScope::Global => store.delete_all(
                    Some(codewhale_runtime::native_memory::MemoryScope::Global),
                    None,
                ),
            };
            result.map(|()| MemoryDelete).map_err(|err| err.to_string())
        })
    }

    fn delete_workspace(&self, workspace: &Path) -> Result<MemoryDelete, String> {
        let store = {
            let app = self.host.app.borrow();
            native_store_from_memory_path(&app.memory_path)
        };
        let workspace = workspace.to_path_buf();
        run_owner_blocking(move || {
            match codewhale_runtime::native_memory::NativeMemoryStore::workspace_id(&workspace) {
                Ok(Some(id)) => store
                    .delete_all(
                        Some(codewhale_runtime::native_memory::MemoryScope::Workspace),
                        Some(&id),
                    )
                    .map(|()| MemoryDelete)
                    .map_err(|err| err.to_string()),
                Ok(None) => {
                    Err("workspace memory requires a git repository with an origin".to_string())
                }
                Err(err) => Err(format!("failed to resolve workspace identity: {err}")),
            }
        })
    }
}

// ---------------------------------------------------------------------------
// Project host adapter (FEAT-021 D1/D3)
// ---------------------------------------------------------------------------

/// Concrete TUI host mapping for the project command group (FEAT-021 D1/D3).
///
/// The only place that touches `App` goal/share/LSP state, `config::config`
/// (cross-group LSP bridge), and the session manager. Every method borrows
/// `App` for one call and converts host values to portable contract values
/// before returning; the `/init` workspace path flows through the existing
/// `WORKSPACE` facet (D2), so no init-specific method exists here.
pub(crate) struct ProjectAdapter<'a> {
    host: SharedCommandHost<'a>,
}

/// Map the TUI-owned goal status onto the portable project status.
fn portable_goal_status(status: codewhale_engine::tools::goal::GoalStatus) -> ProjectGoalStatus {
    match status {
        codewhale_engine::tools::goal::GoalStatus::Active => ProjectGoalStatus::Active,
        codewhale_engine::tools::goal::GoalStatus::Paused => ProjectGoalStatus::Paused,
        codewhale_engine::tools::goal::GoalStatus::Complete => ProjectGoalStatus::Complete,
        codewhale_engine::tools::goal::GoalStatus::Blocked => ProjectGoalStatus::Blocked,
    }
}

/// Map the durable session goal status onto the portable project status.
fn portable_session_goal_status(
    status: codewhale_engine::session_manager::SessionGoalStatus,
) -> ProjectGoalStatus {
    match status {
        codewhale_engine::session_manager::SessionGoalStatus::Active => ProjectGoalStatus::Active,
        codewhale_engine::session_manager::SessionGoalStatus::Paused => ProjectGoalStatus::Paused,
        codewhale_engine::session_manager::SessionGoalStatus::Complete => {
            ProjectGoalStatus::Complete
        }
        codewhale_engine::session_manager::SessionGoalStatus::Blocked => ProjectGoalStatus::Blocked,
    }
}

impl CommandProjectContext for ProjectAdapter<'_> {
    fn lsp_status(&self) -> String {
        let app = self.host.app.borrow();
        codewhale_lsp::approval::render_status(app.lsp_config.as_ref(), &app.workspace)
    }

    fn lsp_approve(&mut self, names: &[&str]) -> Result<String, String> {
        let app = self.host.app.borrow();
        let config = app.lsp_config.as_ref().ok_or_else(|| {
            "No `[lsp]` table in your config, so no language server is configured.".to_owned()
        })?;
        if !config.enabled {
            return Err("Language servers are disabled (`[lsp] enabled = false`).".to_owned());
        }
        if names.is_empty() {
            let mut text = codewhale_lsp::approval::approval_explanation(
                &codewhale_lsp::approval::configured_servers(config),
            );
            text.push_str("\nApprove one with `/lsp approve <name>`.");
            return Ok(text);
        }
        let specs = codewhale_lsp::approval::resolve_names(config, names)?;
        for spec in &specs {
            codewhale_lsp::approval::approve(&app.workspace, spec)?;
        }
        let mut text = codewhale_lsp::approval::approval_explanation(&specs);
        text.push_str("\nApproved for this folder. Withdraw it with `/lsp revoke <name>`.");
        Ok(text)
    }

    fn lsp_revoke(&mut self, names: &[&str]) -> Result<String, String> {
        let app = self.host.app.borrow();
        let config = app.lsp_config.as_ref().ok_or_else(|| {
            "No `[lsp]` table in your config, so no language server is configured.".to_owned()
        })?;
        if names.is_empty() {
            return Err("Name the server to revoke, for example `/lsp revoke rust`.".to_owned());
        }
        let specs = codewhale_lsp::approval::resolve_names(config, names)?;
        let mut lines = Vec::new();
        for spec in &specs {
            let removed = codewhale_lsp::approval::revoke(&app.workspace, spec)?;
            lines.push(if removed {
                format!("Revoked {}; it stops at its next use.", spec.name)
            } else {
                format!("{} had no approval in this folder.", spec.name)
            });
        }
        Ok(lines.join("\n"))
    }

    fn goal_state(&self) -> ProjectGoalState {
        let app = self.host.app.borrow();
        let pending_controls = !app.pending_goal_controls.is_empty();
        let last_known = app.last_known_goal_state.as_ref();
        ProjectGoalState {
            objective: app.goal.objective.clone(),
            status: portable_goal_status(app.goal.status),
            pause_reason: app
                .goal
                .pause_reason
                .map(|reason| reason.label().to_string()),
            started_at_elapsed_seconds: app.goal.started_at.map(|t| t.elapsed().as_secs()),
            time_used_seconds: app.goal.time_used_seconds,
            token_budget: app.goal.token_budget,
            tokens_used: app.goal.tokens_used,
            session_total_tokens: app.session.total_conversation_tokens,
            continuation_count: app.goal.continuation_count,
            pending_controls,
            last_known_objective: last_known.map(|goal| goal.objective.clone()),
            last_known_status: last_known.map(|goal| portable_session_goal_status(goal.status)),
            conversation_present: !app.api_messages.is_empty(),
            is_loading: app.is_loading,
            goal_continuation_waiting: app.goal_continuation_waiting,
        }
    }
}

// ---------------------------------------------------------------------------
// Skill group adapter (FEAT-022 D1/D3)
// ---------------------------------------------------------------------------

/// The single new skills-specific host adapter.
///
/// Owns every concrete skills touch: `App` skill state, `codewhale_skills`
/// discovery/mutation/install/recommend services, `codewhale_plugins` authority
/// verification, `SnapshotRepo`, config/network policy, and the async bridge
/// (`tokio::task::block_in_place`). Portable handlers never name these
/// subsystems (D3); every method returns portable contract values or safe
/// error text (D1).
pub(crate) struct SkillGroupAdapter<'a> {
    host: SharedCommandHost<'a>,
}

/// Bridge a sync slash-command handler back into the async ecosystem.
///
/// We are on the TUI's thread, which is part of the multi-threaded runtime;
/// `block_in_place` + `Handle::current().block_on` bridges sync handlers back
/// into the async ecosystem. Mirrors `groups/skills/skills.rs::run_async`;
/// the legacy copy is removed in Phase 4 when the handlers are ported.
pub(super) fn run_async<F, T>(future: F) -> T
where
    F: std::future::Future<Output = T>,
{
    tokio::task::block_in_place(|| tokio::runtime::Handle::current().block_on(future))
}

pub(crate) fn run_owner_blocking<T, F>(work: F) -> Result<T, String>
where
    T: Send + 'static,
    F: FnOnce() -> Result<T, String> + Send + 'static,
{
    match tokio::runtime::Handle::try_current() {
        Ok(handle) if handle.runtime_flavor() == tokio::runtime::RuntimeFlavor::MultiThread => {
            run_async(async move {
                codewhale_runtime::runtime_control::owner_work(move || {
                    work().map_err(anyhow::Error::msg)
                })
                .await
                .map_err(|error| error.to_string())
            })
        }
        _ => work(),
    }
}

pub(crate) const MAX_LOAD_SESSION_BYTES: u64 = 256 * 1024 * 1024;

pub(crate) fn read_session_file_capped(path: &Path) -> Result<String, String> {
    use std::io::Read as _;
    let len = std::fs::metadata(path)
        .map_err(|err| err.to_string())?
        .len();
    if len > MAX_LOAD_SESSION_BYTES {
        return Err(format!(
            "session file is {len} bytes, over the {MAX_LOAD_SESSION_BYTES}-byte load limit"
        ));
    }
    let mut raw = String::new();
    std::fs::File::open(path)
        .map_err(|err| err.to_string())?
        .take(MAX_LOAD_SESSION_BYTES + 1)
        .read_to_string(&mut raw)
        .map_err(|err| err.to_string())?;
    if raw.len() as u64 > MAX_LOAD_SESSION_BYTES {
        return Err(format!(
            "session file is over the {MAX_LOAD_SESSION_BYTES}-byte load limit"
        ));
    }
    Ok(raw)
}

/// Read the active config knobs for the installer (network policy, max size,
/// registry URL). `Config::load` is cheap and `App` does not carry a `Config`.
/// A config that cannot be loaded refuses the mutation: defaults would drop
/// the user's network policy, size cap and registry URL, the same refusal the
/// Skills Manager path gives.
fn installer_settings() -> Result<(NetworkPolicy, u64, String), String> {
    let cfg = codewhale_plugins::providers::load_config(None, None).map_err(|err| {
        tracing::warn!(error = %err, "skills config unavailable; refusing skill mutation");
        format!("Skill mutation refused: config could not be loaded ({err:#})")
    })?;
    let network = cfg
        .network
        .clone()
        .map(codewhale_net::network_policy::NetworkPolicy::from)
        .unwrap_or_default();
    let skills_cfg = cfg.skills.as_ref();
    let max_size = skills_cfg
        .and_then(|s| s.max_install_size_bytes)
        .unwrap_or(codewhale_skill_install::install::DEFAULT_MAX_SIZE_BYTES);
    let registry_url = skills_cfg
        .and_then(|s| s.registry_url.clone())
        .unwrap_or_else(|| codewhale_skill_install::install::DEFAULT_REGISTRY_URL.to_string());
    Ok((network, max_size, registry_url))
}

/// Resolve the cache destination before loading settings or entering the network bridge.
fn sync_registry_to_cache(cache_dir: Option<PathBuf>) -> Result<SkillSyncOutcome, String> {
    use codewhale_skill_install::install::{SkillSyncOutcome as TuiSyncOutcome, SyncResult};
    let cache_dir =
        cache_dir.ok_or_else(|| "global skill mutations require a home directory".to_string())?;
    let (network, max_size, registry_url) = run_owner_blocking(installer_settings)?;
    let result = run_async(async move {
        codewhale_skill_install::install::sync_registry(
            &network,
            &registry_url,
            &cache_dir,
            max_size,
        )
        .await
    });
    match result {
        Ok(SyncResult::RegistryDenied(host)) => Ok(SkillSyncOutcome::RegistryDenied(host)),
        Ok(SyncResult::RegistryNeedsApproval(host)) => {
            Ok(SkillSyncOutcome::RegistryNeedsApproval(host))
        }
        Ok(SyncResult::Done { outcomes }) => {
            let total = outcomes.len();
            let mut downloaded = 0usize;
            let mut fresh = 0usize;
            let mut failed = 0usize;
            let entries = outcomes
                .into_iter()
                .map(|outcome| match outcome {
                    TuiSyncOutcome::Downloaded { name, path } => {
                        downloaded += 1;
                        SkillSyncEntry::Downloaded {
                            name,
                            path: path.display().to_string(),
                        }
                    }
                    TuiSyncOutcome::Fresh { name } => {
                        fresh += 1;
                        SkillSyncEntry::Fresh { name }
                    }
                    TuiSyncOutcome::Failed { name, reason } => {
                        failed += 1;
                        SkillSyncEntry::Failed { name, reason }
                    }
                    TuiSyncOutcome::Denied { name, host } => {
                        failed += 1;
                        SkillSyncEntry::Denied { name, host }
                    }
                    TuiSyncOutcome::NeedsApproval { name, host } => {
                        failed += 1;
                        SkillSyncEntry::NeedsApproval { name, host }
                    }
                })
                .collect();
            Ok(SkillSyncOutcome::Done {
                total,
                downloaded,
                fresh,
                failed,
                entries,
            })
        }
        Err(err) => Err(format_registry_error("Sync failed", &err)),
    }
}

/// Inspect an anyhow chain and surface a one-line hint pointing at the most
/// common cause of a registry fetch failure (DNS, refused, TLS, HTTP status,
/// timeout). Mirrors `groups/skills/skills.rs::registry_fetch_error_hint`.
fn registry_fetch_error_hint(err: &anyhow::Error) -> Option<&'static str> {
    let msg = format!("{err:#}").to_lowercase();
    if msg.contains("dns")
        || msg.contains("name resolution")
        || msg.contains("getaddrinfo")
        || msg.contains("nodename nor servname")
    {
        Some(
            "Hint: DNS lookup failed. Check internet/DNS connectivity, or override the registry URL in [skills] of ~/.codewhale/config.toml.",
        )
    } else if msg.contains("connection refused")
        || msg.contains("connection reset")
        || msg.contains("connection aborted")
    {
        Some(
            "Hint: connection refused/reset. The registry host may be unreachable from this network (corporate proxy, firewall, offline).",
        )
    } else if msg.contains("tls")
        || msg.contains("certificate")
        || msg.contains("ssl")
        || msg.contains("handshake")
    {
        Some(
            "Hint: TLS handshake failed. The system trust store may be missing the registry's CA, or a TLS-intercepting proxy is rewriting the certificate.",
        )
    } else if msg.contains(" 404") || msg.contains("not found") {
        Some(
            "Hint: registry URL returned 404. Verify the registry URL in [skills] of ~/.codewhale/config.toml.",
        )
    } else if msg.contains(" 401") || msg.contains(" 403") || msg.contains("forbidden") {
        Some(
            "Hint: registry returned an auth error. The registry may require credentials or have been moved.",
        )
    } else if msg.contains(" 429") || msg.contains("rate limit") || msg.contains("too many") {
        Some("Hint: rate-limited by the registry. Try again in a moment.")
    } else if msg.contains("timed out") || msg.contains("timeout") {
        Some("Hint: request timed out. Network may be slow or the registry host may be down.")
    } else {
        None
    }
}

/// Append the actionable hint to a registry fetch error. Mirrors
/// `groups/skills/skills.rs::format_registry_error`.
fn format_registry_error(prefix: &str, err: &anyhow::Error) -> String {
    let mut out = format!("{prefix}: {err:#}");
    if let Some(hint) = registry_fetch_error_hint(err) {
        out.push_str("\n\n");
        out.push_str(hint);
    }
    out
}

/// Discover the enabled visible skills for the current App state.
fn discover_visible(
    workspace: &Path,
    skills_dir: &Path,
    skills_config: &codewhale_runtime::config::SkillsConfig,
    plugins: Option<&codewhale_plugins::PluginRegistry>,
) -> codewhale_skills::SkillRegistry {
    codewhale_skills::discover_for_workspace(workspace, Some(skills_dir), skills_config, plugins)
        .into_enabled()
}

/// Map a TUI skill to its portable projection entry.
fn portable_skill_entry(
    skill: &codewhale_skills::Skill,
    locale: codewhale_localization::Locale,
    skills_config: &codewhale_runtime::config::SkillsConfig,
) -> SkillEntry {
    let source = match &skill.source {
        codewhale_skills::SkillSource::Native => SkillSourceKind::Native,
        codewhale_skills::SkillSource::Plugin {
            plugin_id,
            plugin_name,
            ..
        } => SkillSourceKind::Plugin {
            plugin_name: plugin_name.clone(),
            plugin_id: plugin_id.clone(),
        },
    };
    let path = match &skill.source {
        codewhale_skills::SkillSource::Native => Some(skill.path.display().to_string()),
        codewhale_skills::SkillSource::Plugin { .. } => None,
    };
    let bundled_tier = codewhale_skills::bundled_skill_tier(&skill.name).map(|tier| match tier {
        codewhale_skills::BundledSkillTier::CoreAgentic => SkillBundledTier::CoreAgentic,
        codewhale_skills::BundledSkillTier::FormatTooling => SkillBundledTier::FormatTooling,
    });
    SkillEntry {
        name: skill.name.clone(),
        description: skill.description_for_locale(locale.tag()).to_string(),
        index_note: codewhale_skills::description_index_cap_if_shortened(
            skill.description_for_locale(locale.tag()),
            skills_config,
        )
        .map(|cap| {
            codewhale_localization::tr(
                locale,
                codewhale_localization::MessageId::SkillsIndexDescriptionLimit,
            )
            .replace("{limit}", &cap.to_string())
        }),
        source,
        path,
        bundled_tier,
    }
}

/// Map a TUI mutation receipt to its portable receipt.
fn portable_mutation_receipt(
    receipt: &codewhale_skills::mutation::SkillMutationReceipt,
) -> SkillMutationReceipt {
    use codewhale_skills::mutation::SkillMutationOutcome as TuiOutcome;
    let outcome = match &receipt.outcome {
        TuiOutcome::Installed => SkillMutationOutcome::Installed,
        TuiOutcome::Updated => SkillMutationOutcome::Updated,
        TuiOutcome::NoChange => SkillMutationOutcome::NoChange,
        TuiOutcome::Removed => SkillMutationOutcome::Removed,
        TuiOutcome::Trusted => SkillMutationOutcome::Trusted,
        TuiOutcome::Imported => SkillMutationOutcome::Imported,
        TuiOutcome::AlreadyPresent => SkillMutationOutcome::AlreadyPresent,
        TuiOutcome::NeedsApproval(host) => SkillMutationOutcome::NeedsApproval(host.clone()),
        TuiOutcome::NetworkDenied(host) => SkillMutationOutcome::NetworkDenied(host.clone()),
    };
    SkillMutationReceipt {
        name: receipt.name.clone(),
        safe_target_path: receipt.safe_target_path.clone(),
        outcome,
    }
}

/// Map a portable target scope to the TUI scope.
fn portable_scope(
    scope: Option<SkillTargetScope>,
) -> Option<codewhale_skills::mutation::SkillTargetScope> {
    use codewhale_skills::mutation::SkillTargetScope as TuiScope;
    scope.map(|s| match s {
        SkillTargetScope::Project => TuiScope::Project,
        SkillTargetScope::Global => TuiScope::Global,
    })
}

/// Map a curated registry document to portable entries.
fn portable_registry_entries(
    doc: &codewhale_skill_install::install::RegistryDocument,
) -> Vec<RemoteSkillEntry> {
    doc.skills
        .iter()
        .map(|(name, entry)| RemoteSkillEntry {
            name: name.clone(),
            description: entry.description.clone(),
            source: entry.source.clone(),
        })
        .collect()
}

/// Message shown when a network-policy host requires approval. Moved
/// verbatim from `groups/skills/skills.rs`; the legacy copy is removed in
/// Phase 4. Rendered by the portable handler from the typed outcome.
fn needs_approval_message(host: &str) -> String {
    format!(
        "Network policy requires approval for {host}.\n\
         Add it to your allow list with `/network allow {host}` (or set [network].default = \"allow\" in ~/.codewhale/config.toml), then retry."
    )
}

/// Message shown when a network-policy host is denied. Moved verbatim from
/// `groups/skills/skills.rs`; the legacy copy is removed in Phase 4.
fn network_denied_message(host: &str) -> String {
    format!(
        "Network policy denied access to {host}.\n\
         Remove the deny entry from ~/.codewhale/config.toml under [network] or contact your administrator."
    )
}

impl CommandSkillGroupContext for SkillGroupAdapter<'_> {
    fn skill_registry_projection(&self) -> SkillRegistryProjection {
        let (workspace, skills_dir, skills_config, locale, plugin_view, mode_label, dirs) = {
            let app = self.host.app.borrow();
            let mode = codewhale_skills::SkillDiscoveryMode::from_config(&app.skills_config);
            let dirs = codewhale_skills::skill_directories_for_workspace_and_dir(
                &app.workspace,
                &app.skills_dir,
                mode,
            );
            let mode_label = match mode {
                codewhale_skills::SkillDiscoveryMode::Compatible => "compatible",
                codewhale_skills::SkillDiscoveryMode::CompatibleWithFlatWorkspace => {
                    "compatible (flat workspace enabled)"
                }
                codewhale_skills::SkillDiscoveryMode::CodeWhaleOnly => "codewhale-only",
            };
            (
                app.workspace.clone(),
                app.skills_dir.clone(),
                std::sync::Arc::clone(&app.skills_config),
                app.ui_locale,
                app.extension_plugin_view(),
                mode_label.to_string(),
                dirs.iter()
                    .map(|dir| dir.display().to_string())
                    .collect::<Vec<_>>(),
            )
        };
        let workspace_label = workspace.display().to_string();
        let skills_dir_label = skills_dir.display().to_string();
        let projected = run_owner_blocking(move || {
            let registry = discover_visible(
                &workspace,
                &skills_dir,
                &skills_config,
                Some(plugin_view.as_ref()),
            );
            let bundled_status = codewhale_skills::bundled_skills_status(&skills_config, &registry)
                .map(|status| status.inspection())
                .unwrap_or_default();
            let entries = registry
                .list()
                .iter()
                .map(|skill| portable_skill_entry(skill, locale, &skills_config))
                .collect::<Vec<_>>();
            Ok((
                bundled_status,
                entries,
                registry.warnings().to_vec(),
                registry.len(),
            ))
        });
        let (bundled_status, entries, warnings, total) = match projected {
            Ok(projection) => projection,
            Err(reason) => (Vec::new(), Vec::new(), vec![reason], 0),
        };
        SkillRegistryProjection {
            workspace: workspace_label,
            skills_dir: skills_dir_label,
            mode_label,
            bundled_status,
            dirs,
            entries,
            warnings,
            total,
        }
    }

    fn activate_skill(
        &mut self,
        name: &str,
    ) -> Result<SkillActivationOutcome, SkillActivationError> {
        let (workspace, skills_dir, skills_config, plugin_view) = {
            let app = self.host.app.borrow();
            (
                app.workspace.clone(),
                app.skills_dir.clone(),
                std::sync::Arc::clone(&app.skills_config),
                app.extension_plugin_view(),
            )
        };
        let registry = run_owner_blocking(move || {
            Ok(discover_visible(
                &workspace,
                &skills_dir,
                &skills_config,
                Some(plugin_view.as_ref()),
            ))
        })
        .map_err(|reason| SkillActivationError::InvocationRejected {
            name: name.to_string(),
            reason,
        })?;
        if let Some(skill) = registry.get(name) {
            if !skill.invocation.user_invocable() {
                return Err(SkillActivationError::InvocationRejected {
                    name: skill.name.clone(),
                    reason: "frontmatter does not allow user invocation".into(),
                });
            }
            let plugin_provenance = skill.source.provenance();
            if let Some(provenance) = &plugin_provenance
                && let Err(reason) = provenance.verify_for(
                    &self.host.app.borrow().workspace,
                    Some(self.host.app.borrow().extension_plugin_view().as_ref()),
                )
            {
                return Err(SkillActivationError::PluginRejected {
                    name: skill.name.clone(),
                    reason,
                });
            }
            let skill = skill.clone();
            let instruction = format!(
                "You are now using a skill. Follow these instructions:\n\n# Skill: {}\n\n{}\n\n---\n\nNow respond to the user's request following the above skill instructions.",
                skill.name, skill.body
            );
            let mut app = self.host.app.borrow_mut();
            app.add_message(HistoryCell::System {
                content: format!("Activated skill: {}\n\n{}", skill.name, skill.description),
            });
            app.active_skill = Some(instruction);
            app.active_skill_provenance = plugin_provenance;
            Ok(SkillActivationOutcome {
                name: skill.name,
                description: skill.description,
            })
        } else {
            let available: Vec<String> = registry.list().iter().map(|s| s.name.clone()).collect();
            Err(SkillActivationError::NotFound {
                requested: name.to_string(),
                available,
                warnings: registry.warnings().to_vec(),
            })
        }
    }

    fn install_skill(
        &mut self,
        scope: Option<SkillTargetScope>,
        spec: &str,
    ) -> Result<SkillMutationReceipt, String> {
        use codewhale_skills::mutation::{MutationContext, SkillMutationRequest};
        let source = match codewhale_skill_install::install::InstallSource::parse(spec) {
            Ok(source) => source,
            Err(err) => return Err(format!("Invalid install source: {err}")),
        };
        let target =
            portable_scope(scope).unwrap_or(codewhale_skills::mutation::SkillTargetScope::Global);
        let workspace = self.host.app.borrow().workspace.clone();
        let home = codewhale_paths::user_home();
        let (network, max_size, registry_url) = run_owner_blocking(installer_settings)?;
        let outcome = run_async(async move {
            let ctx = MutationContext {
                workspace: &workspace,
                home: home.as_deref(),
                configured_skills_dir: None,
                network: &network,
                max_size,
                registry_url: &registry_url,
            };
            codewhale_skills::mutation::execute(
                SkillMutationRequest::InstallRemote { source, target },
                &ctx,
            )
            .await
        });
        match outcome {
            Ok(receipt) => Ok(portable_mutation_receipt(&receipt)),
            Err(err) => Err(format!("Install failed: {err:#}")),
        }
    }

    fn update_skill(
        &mut self,
        scope: Option<SkillTargetScope>,
        name: &str,
    ) -> Result<SkillMutationReceipt, String> {
        use codewhale_skills::mutation::{MutationContext, SkillMutationRequest};
        let workspace = self.host.app.borrow().workspace.clone();
        let home = codewhale_paths::user_home();
        let (network, max_size, registry_url) = run_owner_blocking(installer_settings)?;
        let owned_name = name.to_string();
        let scope = portable_scope(scope);
        let outcome = run_async(async move {
            let ctx = MutationContext {
                workspace: &workspace,
                home: home.as_deref(),
                configured_skills_dir: None,
                network: &network,
                max_size,
                registry_url: &registry_url,
            };
            codewhale_skills::mutation::execute(
                SkillMutationRequest::UpdateByName {
                    name: owned_name,
                    scope,
                    expected_digest: None,
                },
                &ctx,
            )
            .await
        });
        match outcome {
            Ok(receipt) => Ok(portable_mutation_receipt(&receipt)),
            Err(err) => Err(format!("Update failed: {err:#}")),
        }
    }

    fn uninstall_skill(
        &mut self,
        scope: Option<SkillTargetScope>,
        name: &str,
    ) -> Result<SkillMutationReceipt, String> {
        use codewhale_skills::mutation::{MutationContext, SkillMutationRequest};
        let workspace = self.host.app.borrow().workspace.clone();
        let home = codewhale_paths::user_home();
        let request = SkillMutationRequest::RemoveByName {
            name: name.to_string(),
            scope: portable_scope(scope),
            expected_digest: None,
        };
        run_owner_blocking(move || {
            let (network, max_size, registry_url) = installer_settings()?;
            let ctx = MutationContext {
                workspace: &workspace,
                home: home.as_deref(),
                configured_skills_dir: None,
                network: &network,
                max_size,
                registry_url: &registry_url,
            };
            codewhale_skills::mutation::execute_sync(request, &ctx)
                .map(|receipt| portable_mutation_receipt(&receipt))
                .map_err(|err| format!("Uninstall failed: {err:#}"))
        })
    }

    fn trust_skill(
        &mut self,
        scope: Option<SkillTargetScope>,
        name: &str,
    ) -> Result<SkillMutationReceipt, String> {
        use codewhale_skills::mutation::{MutationContext, SkillMutationRequest};
        let workspace = self.host.app.borrow().workspace.clone();
        let home = codewhale_paths::user_home();
        let request = SkillMutationRequest::TrustByName {
            name: name.to_string(),
            scope: portable_scope(scope),
            expected_digest: None,
        };
        run_owner_blocking(move || {
            let (network, max_size, registry_url) = installer_settings()?;
            let ctx = MutationContext {
                workspace: &workspace,
                home: home.as_deref(),
                configured_skills_dir: None,
                network: &network,
                max_size,
                registry_url: &registry_url,
            };
            codewhale_skills::mutation::execute_sync(request, &ctx)
                .map(|receipt| portable_mutation_receipt(&receipt))
                .map_err(|err| format!("Trust failed: {err:#}"))
        })
    }

    fn fetch_remote_registry(&mut self) -> Result<RemoteRegistryOutcome, String> {
        let (network, _max_size, registry_url) = run_owner_blocking(installer_settings)?;
        let registry = run_async(async move {
            codewhale_skill_install::install::fetch_registry(&network, &registry_url).await
        });
        match registry {
            Ok(codewhale_skill_install::install::RegistryFetchResult::Loaded(doc)) => {
                Ok(RemoteRegistryOutcome::Loaded {
                    entries: portable_registry_entries(&doc),
                })
            }
            Ok(codewhale_skill_install::install::RegistryFetchResult::NeedsApproval(host)) => {
                Ok(RemoteRegistryOutcome::NeedsApproval(host))
            }
            Ok(codewhale_skill_install::install::RegistryFetchResult::Denied(host)) => {
                Ok(RemoteRegistryOutcome::Denied(host))
            }
            Err(err) => Err(format_registry_error("Failed to fetch registry", &err)),
        }
    }

    fn recommend_skills(&mut self, task: &str) -> Result<Vec<SkillRecommendation>, String> {
        let (network, _max_size, registry_url) = run_owner_blocking(installer_settings)?;
        let registry = run_async(async move {
            codewhale_skill_install::install::fetch_registry(&network, &registry_url).await
        });
        match registry {
            Ok(codewhale_skill_install::install::RegistryFetchResult::Loaded(doc)) => {
                let recommendations =
                    codewhale_skill_install::recommend::recommend_remote_skills(task, &doc, 3);
                Ok(recommendations
                    .into_iter()
                    .map(|recommendation| SkillRecommendation {
                        name: recommendation.name.to_string(),
                        description: recommendation.entry.description.clone(),
                        matched_terms: recommendation.matched_terms.clone(),
                    })
                    .collect())
            }
            Ok(codewhale_skill_install::install::RegistryFetchResult::NeedsApproval(host)) => {
                Err(needs_approval_message(&host))
            }
            Ok(codewhale_skill_install::install::RegistryFetchResult::Denied(host)) => {
                Err(network_denied_message(&host))
            }
            Err(err) => Err(format_registry_error("Failed to fetch registry", &err)),
        }
    }

    fn sync_registry(&mut self) -> Result<SkillSyncOutcome, String> {
        sync_registry_to_cache(codewhale_skill_install::install::default_cache_skills_dir())
    }

    fn run_review(&mut self) -> Result<ReviewOutcome, String> {
        let skills_dir = self.host.app.borrow().skills_dir.clone();
        let global_dir = codewhale_skills::default_skills_dir();
        let scan_dir = skills_dir.clone();
        let scan_global_dir = global_dir.clone();
        let (warnings, skill) = run_owner_blocking(move || {
            let registry = codewhale_skills::SkillRegistry::discover(&scan_dir).into_enabled();
            let mut warnings: Vec<String> = registry.warnings().to_vec();
            let mut skill = registry.get("review").cloned();

            if skill.is_none() && scan_global_dir != scan_dir {
                let registry =
                    codewhale_skills::SkillRegistry::discover(&scan_global_dir).into_enabled();
                if warnings.is_empty() {
                    warnings = registry.warnings().to_vec();
                } else if !registry.warnings().is_empty() {
                    warnings.extend(registry.warnings().iter().cloned());
                }
                skill = registry.get("review").cloned();
            }
            Ok((warnings, skill))
        })?;

        match skill {
            Some(skill) => {
                if !skill.invocation.user_invocable() {
                    return Err(format!(
                        "Skill '{}' does not allow user invocation",
                        skill.name
                    ));
                }
                // Host-side side effects (D2): session-message insertion and
                // active-skill mutation are authoritative App operations; the
                // portable handler renders no success message (baseline emits
                // only the SendMessage action) and never touches App.
                let instruction = format!(
                    "You are now using a skill. Follow these instructions:\n\n# Skill: {}\n\n{}\n\n---\n\nNow respond to the user's request following the above skill instructions.",
                    skill.name, skill.body
                );
                let mut app = self.host.app.borrow_mut();
                app.add_message(HistoryCell::System {
                    content: format!("Activated skill: {}\n\n{}", skill.name, skill.description),
                });
                app.active_skill = Some(instruction);
                app.active_skill_provenance = None;
                Ok(ReviewOutcome::Ready)
            }
            None => Ok(ReviewOutcome::NotFound {
                skills_dir: skills_dir.display().to_string(),
                global_dir: global_dir.display().to_string(),
                warnings,
            }),
        }
    }

    fn snapshot_list(&mut self, limit: usize) -> Result<Vec<SnapshotEntry>, String> {
        let workspace = self.host.app.borrow().workspace.clone();
        run_owner_blocking(move || {
            let repo =
                codewhale_snapshot::SnapshotRepo::open_or_init(&workspace).map_err(|err| {
                    format!(
                        "Snapshot repo unavailable for {}: {err}",
                        workspace.display(),
                    )
                })?;
            let snapshots = repo
                .list(limit)
                .map_err(|err| format!("Failed to list snapshots: {err}"))?;
            Ok(snapshots
                .into_iter()
                .map(|snapshot| SnapshotEntry {
                    id: snapshot.id.into_string(),
                    label: snapshot.label,
                    timestamp: snapshot.timestamp,
                })
                .collect())
        })
    }

    fn restore_snapshot(&mut self, id: &str) -> Result<(), String> {
        if let Some(refusal) =
            debug_operations::active_turn_restore_refusal(&self.host.app.borrow())
        {
            return Err(refusal);
        }
        let workspace = self.host.app.borrow().workspace.clone();
        let id = id.to_owned();
        let restore = move || {
            let repo = match codewhale_snapshot::SnapshotRepo::open_or_init(&workspace) {
                Ok(repo) => repo,
                Err(err) => {
                    return Err(format!(
                        "Snapshot repo unavailable for {}: {err}",
                        workspace.display(),
                    ));
                }
            };
            let id = codewhale_snapshot::SnapshotId::parse(&id)
                .map_err(|err| format!("Restore failed: {err}"))?;
            repo.restore(&id)
                .map_err(|err| format!("Restore failed: {err}"))
        };
        // Standalone synchronous hosts have no runtime worker to protect.
        // Live TUI dispatch uses the existing bridge and blocking pool for
        // the entire restore, including its mandatory safety snapshot.
        if tokio::runtime::Handle::try_current().is_err() {
            return restore();
        }
        // A sealed test's home must follow the work onto the blocking pool.
        #[cfg(test)]
        let ticket = crate::test_support::env_scope_ticket();
        run_async(async move {
            tokio::task::spawn_blocking(move || {
                #[cfg(test)]
                let _membership = crate::test_support::join_env_scope(ticket);
                restore()
            })
            .await
            .map_err(|error| format!("Restore task failed: {error}"))?
        })
    }

    fn approval_state(&self) -> CommandApprovalState {
        let app = self.host.app.borrow();
        CommandApprovalState {
            yolo: app.yolo,
            trust_mode: app.trust_mode,
        }
    }
}

// ---------------------------------------------------------------------------
// Plugin host adapter (FEAT-020 D1/D11)
// ---------------------------------------------------------------------------

/// Plugin host-data adapter (FEAT-020 D1/D11).
///
/// Owns every concrete plugin service the live `/plugin` branch closure
/// consumes: registry reads/mutations, the async mutation/network-policy
/// bridge (D11), export, legacy executable-tool scan, Kimi managed import,
/// and the marketplace store. That store projects the bundled first-party
/// catalog alongside locally added catalogs for every host surface.
/// Every method borrows `App` only for the duration of one call and converts
/// host values to portable contract values before returning. Handlers receive
/// only the portable facet and never name `PluginRegistry`, `LoadedPlugin`,
/// `Config`, or another concrete host service.
pub(crate) struct PluginAdapter<'a> {
    host: SharedCommandHost<'a>,
}

/// Convert a TUI-owned diagnostic to the portable contract diagnostic.
fn portable_diagnostic(
    diagnostic: &codewhale_plugins::types::PluginDiagnostic,
) -> PluginDiagnostic {
    PluginDiagnostic {
        level: match diagnostic.level {
            codewhale_plugins::types::PluginDiagnosticLevel::Warning => {
                PluginDiagnosticLevel::Warning
            }
            codewhale_plugins::types::PluginDiagnosticLevel::Error => PluginDiagnosticLevel::Error,
        },
        code: diagnostic.code.to_string(),
        message: diagnostic.message.clone(),
        path: diagnostic.path.clone(),
    }
}

/// Convert a TUI marketplace diagnostic into the portable contract diagnostic.
fn portable_marketplace_diagnostic(
    diagnostic: &codewhale_plugins::marketplace::types::MarketplaceDiagnostic,
) -> PluginDiagnostic {
    PluginDiagnostic {
        level: match diagnostic.level {
            codewhale_plugins::types::PluginDiagnosticLevel::Warning => {
                PluginDiagnosticLevel::Warning
            }
            codewhale_plugins::types::PluginDiagnosticLevel::Error => PluginDiagnosticLevel::Error,
        },
        code: diagnostic.code.clone(),
        message: diagnostic.message.clone(),
        path: None,
    }
}

/// Localize who approved a plugin using the same English phrases as
/// `codewhale_plugins::host_services::approver_label`.
pub(crate) fn localized_approver_label(
    locale: Locale,
    approver: Option<&codewhale_plugins::host_services::PluginApprover>,
) -> String {
    use codewhale_plugins::host_services::{AgentPosture, PluginApprover};
    let id = match approver {
        Some(PluginApprover::Person { .. }) => MessageId::CmdPluginAuditApprovedByYou,
        Some(PluginApprover::Agent(agent)) => match agent.posture {
            AgentPosture::FullAccess => MessageId::CmdPluginAuditApprovedByAgentFullAccess,
            AgentPosture::AutoReview => MessageId::CmdPluginAuditApprovedByAgentAutoReview,
            AgentPosture::CommandLine => MessageId::CmdPluginAuditApprovedByAgentShell,
        },
        Some(PluginApprover::CommandLine) => MessageId::CmdPluginAuditApprovedByCommandLine,
        None => MessageId::CmdPluginAuditApprovedByUnknown,
    };
    tr(locale, id).into_owned()
}

/// Localize who turned a plugin on.
pub(crate) fn localized_turned_on_by_label(
    locale: Locale,
    approver: Option<&codewhale_plugins::host_services::PluginApprover>,
) -> String {
    use codewhale_plugins::host_services::{AgentPosture, PluginApprover};
    let id = match approver {
        Some(PluginApprover::Person { .. }) => MessageId::CmdPluginAuditTurnedOnByYou,
        Some(PluginApprover::Agent(agent)) => match agent.posture {
            AgentPosture::FullAccess => MessageId::CmdPluginAuditTurnedOnByAgentFullAccess,
            AgentPosture::AutoReview => MessageId::CmdPluginAuditTurnedOnByAgentAutoReview,
            AgentPosture::CommandLine => MessageId::CmdPluginAuditTurnedOnByAgentShell,
        },
        Some(PluginApprover::CommandLine) => MessageId::CmdPluginAuditTurnedOnByCommandLine,
        None => MessageId::CmdPluginAuditTurnedOnByUnknown,
    };
    tr(locale, id).into_owned()
}

/// Convert a TUI-owned loaded plugin into the portable list summary.
fn portable_summary(
    plugin: &codewhale_plugins::types::LoadedPlugin,
    locale: Locale,
) -> PluginSummary {
    use codewhale_plugins::host_services::{
        PluginApprover, PluginCohort, cohort_of, short_review_date, workspace_folder_name,
    };
    let review_display = if plugin.trusted()
        && matches!(
            plugin.approved_by,
            Some(PluginApprover::Agent(_) | PluginApprover::CommandLine)
        ) {
        Some(tr(locale, MessageId::ExtensionsTrustNotReviewed).into_owned())
    } else {
        None
    };
    let approver = if plugin.trusted() || plugin.approved_by.is_some() {
        Some(localized_approver_label(
            locale,
            plugin.approved_by.as_ref(),
        ))
    } else {
        None
    };
    let reviewed_date = plugin
        .reviewed_at
        .as_deref()
        .map(|ts| short_review_date(ts).to_string());
    let enabled_by = plugin
        .enabled
        .then(|| localized_turned_on_by_label(locale, plugin.enabled_by.as_ref()));
    let reach_folder = plugin
        .approved_by
        .as_ref()
        .and_then(PluginApprover::agent_workspace)
        .map(|ws| workspace_folder_name(ws).to_string());
    let process_note = matches!(
        cohort_of(plugin.approved_by.as_ref()),
        PluginCohort::Agent { .. }
    )
    .then(|| tr(locale, MessageId::CmdPluginAuditAgentProcessNote).into_owned());
    PluginSummary {
        name: plugin.name().to_string(),
        id: plugin.id.as_str().to_string(),
        state_label: plugin.state_label().to_string(),
        scope: plugin.scope.as_str().to_string(),
        trust_status: plugin.trust_status.as_str().to_string(),
        review_display,
        approver,
        reviewed_date,
        enabled_by,
        reach_folder,
        outside_reach: plugin.outside_reach,
        process_note,
        compatibility: plugin.compatibility().as_str().to_string(),
        inventory: plugin.inventory.summary(),
        active: plugin.active(),
        trusted: plugin.trusted(),
        enabled: plugin.enabled,
    }
}

fn plugin_command_names(plugin: &codewhale_plugins::types::LoadedPlugin) -> Vec<String> {
    let mut names = std::collections::BTreeSet::new();
    for path in &plugin.components.commands {
        let entries = crate::commands::user_commands::load_command_entries_from_component(path);
        if !entries.is_empty() {
            for (stem, content, file_path) in entries {
                let resolved = crate::commands::user_registry::resolved_command_name(
                    stem, &content, &file_path,
                );
                if !resolved.is_empty() {
                    names.insert(format!("/{resolved}"));
                }
            }
            continue;
        }
        if path.is_file()
            && path.extension().and_then(|ext| ext.to_str()) == Some("md")
            && let Some(stem) = path.file_stem().and_then(|stem| stem.to_str())
        {
            let lower = stem.to_lowercase();
            if !lower.is_empty() {
                names.insert(format!("/{lower}"));
            }
        }
    }
    names.into_iter().collect()
}

fn plugin_profile_names(plugin: &codewhale_plugins::types::LoadedPlugin) -> Vec<String> {
    let authority = codewhale_config::PluginAuthority {
        plugin_id: plugin.id.clone(),
        plugin_name: plugin.name().to_string(),
        workspace: plugin.canonical_root.clone(),
        state_path: plugin.canonical_root.clone(),
        managed_policy_path: None,
        managed_policy_source: None,
        source_manifest: plugin.canonical_root.clone(),
        staged_manifest: plugin.canonical_root.clone(),
        content_hash: plugin.content_hash.clone(),
        capability_hash: plugin.capability_hash.clone(),
        state_generation: plugin.state_generation,
    };
    let mut names = std::collections::BTreeSet::new();
    for path in &plugin.components.agents {
        if let Ok((profiles, issues)) =
            codewhale_engine::fleet::profile::load_plugin_agent_profiles_from_component(
                path, &authority,
            )
        {
            for profile in profiles {
                names.insert(profile.id);
            }
            for issue in issues {
                names.insert(issue.id);
            }
        } else if path.extension().and_then(|ext| ext.to_str()) == Some("toml")
            && let Some(stem) = path.file_stem().and_then(|stem| stem.to_str())
        {
            names.insert(stem.to_string());
        }
    }
    names.into_iter().collect()
}

/// Convert one TUI MCP server config into the portable review detail.
fn portable_mcp_server(
    name: &str,
    server: &codewhale_mcp::config::McpServerConfig,
) -> PluginMcpServerDetail {
    let transport = if server.url.is_some() {
        PluginMcpTransport::Http
    } else if server.command.is_some() {
        PluginMcpTransport::Stdio
    } else {
        PluginMcpTransport::Invalid
    };
    let mut env = server
        .env
        .iter()
        .map(|(k, v)| (k.clone(), v.clone()))
        .collect::<Vec<_>>();
    env.sort_unstable();
    let mut env_headers = server
        .env_headers
        .iter()
        .map(|(k, v)| (k.clone(), v.clone()))
        .collect::<Vec<_>>();
    env_headers.sort_unstable();
    PluginMcpServerDetail {
        name: name.to_string(),
        transport,
        command: server.command.clone(),
        argv: server.args.clone(),
        cwd: server.cwd.clone(),
        env,
        url: server.url.clone(),
        env_headers,
        bearer_token_env_var: server.bearer_token_env_var.clone(),
        connect_timeout_secs: server.connect_timeout,
        execute_timeout_secs: server.execute_timeout,
        read_timeout_secs: server.read_timeout,
        required: server.required,
        enabled_tools: server.enabled_tools.clone(),
        disabled_tools: server.disabled_tools.clone(),
        enabled: server.is_enabled(),
    }
}

/// Convert a TUI-owned loaded plugin into the portable full detail.
pub(crate) fn portable_detail(
    plugin: &codewhale_plugins::types::LoadedPlugin,
    registry: Option<&codewhale_plugins::PluginRegistry>,
    locale: Locale,
) -> PluginDetail {
    use codewhale_plugins::host_services::{
        PluginApprover, PluginCohort, cohort_of, offered, short_review_date, workspace_folder_name,
    };
    let mcp_servers = plugin
        .manifest
        .mcp_servers
        .as_ref()
        .map(|servers| {
            let mut list = servers
                .iter()
                .map(|(name, server)| portable_mcp_server(name, server))
                .collect::<Vec<_>>();
            list.sort_by(|a, b| a.name.cmp(&b.name));
            list
        })
        .unwrap_or_default();
    let trust_display = if plugin.trusted()
        && matches!(
            plugin.approved_by,
            Some(PluginApprover::Agent(_) | PluginApprover::CommandLine)
        ) {
        Some(tr(locale, MessageId::ExtensionsTrustNotReviewed).into_owned())
    } else {
        None
    };
    let approver = if plugin.trusted() || plugin.approved_by.is_some() {
        Some(localized_approver_label(
            locale,
            plugin.approved_by.as_ref(),
        ))
    } else {
        None
    };
    let reviewed_date = plugin
        .reviewed_at
        .as_deref()
        .map(|ts| short_review_date(ts).to_string());
    let enabled_by = plugin
        .enabled
        .then(|| localized_turned_on_by_label(locale, plugin.enabled_by.as_ref()));
    let agent_thread_id = match plugin.approved_by.as_ref() {
        Some(PluginApprover::Agent(agent)) => agent.thread_id.clone(),
        _ => None,
    };
    let agent_workspace_path = plugin
        .approved_by
        .as_ref()
        .and_then(PluginApprover::agent_workspace)
        .map(str::to_string);
    let reach_folder = agent_workspace_path
        .as_deref()
        .map(|ws| workspace_folder_name(ws).to_string());
    let process_note = matches!(
        cohort_of(plugin.approved_by.as_ref()),
        PluginCohort::Agent { .. }
    )
    .then(|| tr(locale, MessageId::CmdPluginAuditAgentProcessNote).into_owned());
    let host_service_review = registry.and_then(|reg| match plugin.approved_by.as_ref() {
        Some(approver) => reg.host_service_review_for(plugin.id.as_str(), approver),
        None => reg.host_service_review(plugin.id.as_str()),
    });
    let host_services = match host_service_review {
        Some(review) => review
            .lines
            .into_iter()
            .map(|line| {
                let can_use = line.offered && plugin.host_services.contains(&line.service);
                let withheld_by = if can_use {
                    line.withheld_by.into_iter().map(|peer| peer.name).collect()
                } else {
                    Vec::new()
                };
                PluginHostServiceDetail {
                    service: format!("{} ({})", line.service.name(), line.service.label()),
                    can_use,
                    withheld_by,
                }
            })
            .collect(),
        None => plugin
            .inventory
            .host_services
            .iter()
            .copied()
            .map(|service| PluginHostServiceDetail {
                service: format!("{} ({})", service.name(), service.label()),
                can_use: offered(service) && plugin.host_services.contains(&service),
                withheld_by: Vec::new(),
            })
            .collect(),
    };
    let earlier_reviews = plugin
        .earlier_review_history()
        .iter()
        .map(|entry| PluginEarlierReview {
            reviewed_at: short_review_date(&entry.reviewed_at).to_string(),
            approver: localized_approver_label(locale, entry.approved_by.as_ref()),
        })
        .collect();
    PluginDetail {
        name: plugin.name().to_string(),
        id: plugin.id.as_str().to_string(),
        inventory_summary: plugin.inventory.summary(),
        version: plugin.manifest.plugin.version.clone(),
        origin: plugin.origin.as_str().to_string(),
        scope: plugin.scope.as_str().to_string(),
        state_label: plugin.state_label().to_string(),
        trust_status: plugin.trust_status.as_str().to_string(),
        trust_display,
        approver,
        reviewed_date,
        enabled_by,
        agent_thread_id,
        agent_workspace_path,
        reach_folder,
        outside_reach: plugin.outside_reach,
        process_note,
        host_services,
        earlier_reviews,
        compatibility: plugin.compatibility().as_str().to_string(),
        content_hash: plugin.content_hash.clone(),
        capability_hash: plugin.capability_hash.clone(),
        canonical_root: plugin.canonical_root.clone(),
        active: plugin.active(),
        trusted: plugin.trusted(),
        enabled: plugin.enabled,
        unsupported_labels: plugin
            .inventory
            .unsupported_labels()
            .into_iter()
            .map(str::to_string)
            .collect(),
        supported_labels: plugin
            .inventory
            .supported_labels()
            .into_iter()
            .map(str::to_string)
            .collect(),
        skills: plugin
            .skill_snapshots
            .iter()
            .map(|skill| format!("{}:{}", plugin.name(), skill.name))
            .collect(),
        commands: plugin_command_names(plugin),
        profiles: plugin_profile_names(plugin),
        filesystem_roots: plugin.inventory.filesystem_roots.clone(),
        network_hosts: plugin.inventory.network_hosts.clone(),
        stdio_mcp_servers: plugin.inventory.stdio_mcp_servers,
        lifecycle_mutation: plugin.inventory.lifecycle_mutation,
        mcp_servers,
        diagnostics: plugin.diagnostics.iter().map(portable_diagnostic).collect(),
    }
}

/// Convert a TUI mutation receipt into the portable contract receipt.
fn portable_plugin_mutation_receipt(
    receipt: &codewhale_plugins::mutation::PluginMutationReceipt,
) -> PluginMutationReceipt {
    let outcome = match &receipt.outcome {
        codewhale_plugins::mutation::PluginMutationOutcome::Installed => {
            PluginMutationOutcome::Installed
        }
        codewhale_plugins::mutation::PluginMutationOutcome::Updated => {
            PluginMutationOutcome::Updated
        }
        codewhale_plugins::mutation::PluginMutationOutcome::NoChange => {
            PluginMutationOutcome::NoChange
        }
        codewhale_plugins::mutation::PluginMutationOutcome::Uninstalled => {
            PluginMutationOutcome::Uninstalled
        }
        codewhale_plugins::mutation::PluginMutationOutcome::NeedsApproval(host) => {
            PluginMutationOutcome::NeedsApproval(host.clone())
        }
        codewhale_plugins::mutation::PluginMutationOutcome::NetworkDenied(host) => {
            PluginMutationOutcome::NetworkDenied(host.clone())
        }
    };
    PluginMutationReceipt {
        name: receipt.name.clone(),
        path: receipt.path.clone(),
        content_hash: receipt.content_hash.clone(),
        installed_content_hash: receipt.installed_content_hash.clone(),
        outcome,
    }
}

/// Convert a TUI export receipt into the portable contract receipt.
fn portable_export_receipt(
    receipt: &codewhale_plugins::export::PluginExportReceipt,
) -> PluginExportReceipt {
    PluginExportReceipt {
        exported_name: receipt.exported_name.clone(),
        target: receipt.target.clone(),
        display_name: receipt.display_name.clone(),
        wrote_mcp_json: receipt.wrote_mcp_json,
        files_copied: receipt.files_copied as u64,
        skills_normalized: receipt.skills_normalized,
    }
}

/// Convert one TUI legacy tool entry into the portable value.
fn portable_legacy_tool(
    path: &Path,
    metadata: &codewhale_engine::tools::plugin::PluginMetadata,
) -> PluginLegacyTool {
    PluginLegacyTool {
        name: metadata.name.clone(),
        description: metadata.description.clone(),
        approval: match metadata.approval {
            codewhale_engine::tools::spec::ApprovalRequirement::Auto => "auto",
            codewhale_engine::tools::spec::ApprovalRequirement::Suggest => "suggest",
            codewhale_engine::tools::spec::ApprovalRequirement::Required => "required",
        }
        .to_string(),
        input_schema: Some(
            serde_json::to_string_pretty(&metadata.input_schema).unwrap_or_default(),
        ),
        path: path.to_path_buf(),
    }
}

/// Convert one TUI marketplace candidate into the portable value.
fn portable_marketplace_candidate(
    entry: &codewhale_plugins::marketplace::store::StoredMarketplaceCatalog,
    candidate: &codewhale_plugins::marketplace::types::MarketplaceCandidate,
    registry: &codewhale_plugins::PluginRegistry,
) -> PluginMarketplaceCandidate {
    use codewhale_plugins::marketplace::document::{
        CatalogInstallResolution, resolve_candidate_install,
    };
    let install_plan = match resolve_candidate_install(entry, candidate, registry) {
        CatalogInstallResolution::Supported { spec, source_kind } => {
            PluginMarketplaceInstallPlan::Supported { spec, source_kind }
        }
        CatalogInstallResolution::AlreadyPresent { plugin, reason } => {
            PluginMarketplaceInstallPlan::AlreadyPresent {
                selector: plugin.id.as_str().to_string(),
                reason,
            }
        }
        CatalogInstallResolution::Unsupported { reason } => {
            PluginMarketplaceInstallPlan::Unsupported { reason }
        }
        CatalogInstallResolution::HasErrors { diagnostics } => {
            PluginMarketplaceInstallPlan::Unsupported {
                reason: diagnostics,
            }
        }
    };
    PluginMarketplaceCandidate {
        name: candidate.name.clone(),
        display_name: candidate.display_name.clone(),
        version: candidate.version.clone(),
        tier: candidate.provenance.tier.as_str().to_string(),
        compatibility: candidate
            .compatibility
            .as_ref()
            .map(|c| c.as_str().to_string()),
        install_plan,
        description: candidate.description.clone(),
        homepage: candidate.homepage.clone(),
        repository: candidate.repository.clone(),
        author: candidate.author.clone(),
        license: candidate.license.clone(),
        keywords: candidate.keywords.clone(),
        when: candidate.when.as_ref().map(|when| format!("{when:?}")),
        diagnostics: candidate
            .diagnostics
            .iter()
            .map(portable_marketplace_diagnostic)
            .collect(),
        has_errors: candidate.has_errors(),
    }
}

/// Convert one stored TUI marketplace catalog (with its source path).
fn portable_marketplace_catalog_with_source(
    entry: &codewhale_plugins::marketplace::store::StoredMarketplaceCatalog,
    registry: &codewhale_plugins::PluginRegistry,
) -> PluginMarketplaceCatalog {
    let catalog = &entry.catalog;
    PluginMarketplaceCatalog {
        id: catalog.id.as_str().to_string(),
        source_path: Some(entry.source_path.clone()),
        display_name: catalog.display_name.clone(),
        description: catalog.description.clone(),
        format: catalog.format.as_str().to_string(),
        tier: catalog.provenance.tier.as_str().to_string(),
        publisher: catalog.provenance.publisher.clone(),
        total_candidates: catalog.total_candidates(),
        warning_count: catalog.warning_count(),
        candidates: catalog
            .candidates
            .iter()
            .map(|candidate| portable_marketplace_candidate(entry, candidate, registry))
            .collect(),
        diagnostics: catalog
            .diagnostics
            .iter()
            .map(portable_marketplace_diagnostic)
            .collect(),
    }
}

/// Kimi managed-plugin scan (host-side, FEAT-020 D1). Mirrors the legacy
/// `/plugin import kimi` scan exactly: only immediate canonical children of
/// `~/.kimi-code/plugins/managed`, rejecting symlinks/reparse points,
/// non-directories, and children that escape the root. Returns portable
/// candidate values; rejection reasons cross as safe text.
fn scan_managed_plugins_portable(
    home_override: Option<&Path>,
) -> Result<PluginManagedScan, String> {
    use std::fs;
    use std::path::PathBuf;

    const MAX_MANAGED_CHILDREN: usize = 128;
    const KIMI_PLUGIN_JSON_NAME: &str = codewhale_plugins::agent_plugin::KIMI_PLUGIN_JSON_NAME;

    struct Candidate {
        name: String,
        version: String,
        license: Option<String>,
        canonical_path: PathBuf,
        content_hash: String,
        capability_hash: String,
        inventory: String,
        applicable: bool,
    }

    fn inspect_candidate(canonical_path: &Path) -> Result<Candidate, String> {
        let manifest_path = canonical_path.join(KIMI_PLUGIN_JSON_NAME);
        let metadata = fs::symlink_metadata(&manifest_path).map_err(|error| {
            format!(
                "Kimi manifest unreadable at {}: {}",
                canonical_path.display(),
                error
            )
        })?;
        if codewhale_util::path_identity::metadata_is_link_or_reparse(&metadata)
            || !metadata.is_file()
        {
            return Err(format!(
                "Kimi manifest must be a regular file at {}",
                canonical_path.display()
            ));
        }
        let validated =
            codewhale_plugins::manifest::PluginManifest::validate_from_path(&manifest_path)
                .map_err(|error| {
                    format!(
                        "Kimi manifest invalid at {}: {error}",
                        canonical_path.display()
                    )
                })?;
        let name = validated.manifest.plugin.name.clone();
        if canonical_path.file_name().and_then(|part| part.to_str()) != Some(name.as_str()) {
            return Err(format!(
                "Kimi directory name `{}` does not match manifest name `{}`",
                canonical_path.display(),
                name
            ));
        }
        Ok(Candidate {
            name,
            version: validated.manifest.plugin.version.clone(),
            license: validated.manifest.plugin.license.clone(),
            canonical_path: validated.canonical_root,
            content_hash: validated.content_hash,
            capability_hash: validated.capability_hash,
            inventory: validated.inventory.summary(),
            applicable: validated.applicable,
        })
    }

    let home = match home_override {
        Some(home) => home.to_path_buf(),
        None => codewhale_paths::user_home().ok_or_else(|| {
            tr(
                codewhale_localization::Locale::En,
                codewhale_localization::MessageId::PluginKimiHomeMissing,
            )
            .into_owned()
            .to_string()
        })?,
    };
    let configured_root = home.join(".kimi-code/plugins/managed");
    let metadata = match fs::symlink_metadata(&configured_root) {
        Ok(metadata) => metadata,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
            return Ok(PluginManagedScan {
                root: configured_root,
                candidates: Vec::new(),
                rejected: Vec::new(),
            });
        }
        Err(error) => {
            let root_text = escape_review_text(
                &configured_root.display().to_string(),
                ReviewTextContext::Prose,
            );
            let error_text = escape_review_text(&error.to_string(), ReviewTextContext::Prose);
            return Err(tr(
                codewhale_localization::Locale::En,
                codewhale_localization::MessageId::PluginKimiRootInspectFailed,
            )
            .replace("{root}", &root_text)
            .replace("{error}", &error_text));
        }
    };
    if codewhale_util::path_identity::metadata_is_link_or_reparse(&metadata) || !metadata.is_dir() {
        let root_text = escape_review_text(
            &configured_root.display().to_string(),
            ReviewTextContext::Prose,
        );
        return Err(tr(
            codewhale_localization::Locale::En,
            codewhale_localization::MessageId::PluginKimiRootMustBeDirectory,
        )
        .replace("{root}", &root_text));
    }
    let canonical_root = configured_root.canonicalize().map_err(|error| {
        let root_text = escape_review_text(
            &configured_root.display().to_string(),
            ReviewTextContext::Prose,
        );
        let error_text = escape_review_text(&error.to_string(), ReviewTextContext::Prose);
        tr(
            codewhale_localization::Locale::En,
            codewhale_localization::MessageId::PluginKimiRootCanonicalizeFailed,
        )
        .replace("{root}", &root_text)
        .replace("{error}", &error_text)
    })?;
    let mut entries = fs::read_dir(&canonical_root)
        .map_err(|error| {
            let root_text = escape_review_text(
                &canonical_root.display().to_string(),
                ReviewTextContext::Prose,
            );
            let error_text = escape_review_text(&error.to_string(), ReviewTextContext::Prose);
            tr(
                codewhale_localization::Locale::En,
                codewhale_localization::MessageId::PluginKimiRootListFailed,
            )
            .replace("{root}", &root_text)
            .replace("{error}", &error_text)
        })?
        .collect::<Result<Vec<_>, _>>()
        .map_err(|error| {
            let error_text = escape_review_text(&error.to_string(), ReviewTextContext::Prose);
            tr(
                codewhale_localization::Locale::En,
                codewhale_localization::MessageId::PluginKimiEntryReadFailed,
            )
            .replace("{error}", &error_text)
        })?;
    if entries.len() > MAX_MANAGED_CHILDREN {
        return Err(tr(
            codewhale_localization::Locale::En,
            codewhale_localization::MessageId::PluginKimiEntryLimit,
        )
        .replace("{count}", &entries.len().to_string())
        .replace("{max}", &MAX_MANAGED_CHILDREN.to_string()));
    }
    entries.sort_by_key(fs::DirEntry::file_name);

    let mut candidates = Vec::new();
    let mut rejected = Vec::new();
    for entry in entries {
        let path = entry.path();
        let metadata = match fs::symlink_metadata(&path) {
            Ok(metadata) => metadata,
            Err(error) => {
                let path_text =
                    escape_review_text(&path.display().to_string(), ReviewTextContext::Prose);
                let error_text = escape_review_text(&error.to_string(), ReviewTextContext::Prose);
                rejected.push(
                    tr(
                        codewhale_localization::Locale::En,
                        codewhale_localization::MessageId::PluginKimiEntryInspectFailed,
                    )
                    .replace("{path}", &path_text)
                    .replace("{error}", &error_text),
                );
                continue;
            }
        };
        if codewhale_util::path_identity::metadata_is_link_or_reparse(&metadata) {
            let path_text = escape_review_path(&path, ReviewTextContext::Prose);
            rejected.push(
                tr(
                    codewhale_localization::Locale::En,
                    codewhale_localization::MessageId::PluginKimiEntryLinksRefused,
                )
                .replace("{path}", &path_text),
            );
            continue;
        }
        if !metadata.is_dir() {
            continue;
        }
        let canonical_path = match path.canonicalize() {
            Ok(path) if path.parent() == Some(canonical_root.as_path()) => path,
            Ok(canonical_path) => {
                let path_text =
                    escape_review_text(&path.display().to_string(), ReviewTextContext::Prose);
                let canonical_text = escape_review_text(
                    &canonical_path.display().to_string(),
                    ReviewTextContext::Prose,
                );
                rejected.push(
                    tr(
                        codewhale_localization::Locale::En,
                        codewhale_localization::MessageId::PluginKimiEntryOutsideRoot,
                    )
                    .replace("{path}", &path_text)
                    .replace("{canonical_path}", &canonical_text),
                );
                continue;
            }
            Err(error) => {
                let path_text =
                    escape_review_text(&path.display().to_string(), ReviewTextContext::Prose);
                let error_text = escape_review_text(&error.to_string(), ReviewTextContext::Prose);
                rejected.push(
                    tr(
                        codewhale_localization::Locale::En,
                        codewhale_localization::MessageId::PluginKimiEntryCanonicalizeFailed,
                    )
                    .replace("{path}", &path_text)
                    .replace("{error}", &error_text),
                );
                continue;
            }
        };
        match inspect_candidate(&canonical_path) {
            Ok(candidate) => candidates.push(candidate),
            Err(error) => rejected.push(error),
        }
    }
    candidates.sort_by(|left, right| left.name.cmp(&right.name));
    Ok(PluginManagedScan {
        root: canonical_root,
        candidates: candidates
            .into_iter()
            .map(|candidate| PluginManagedCandidate {
                name: candidate.name,
                version: candidate.version,
                license: candidate.license,
                canonical_path: candidate.canonical_path,
                content_hash: candidate.content_hash,
                capability_hash: candidate.capability_hash,
                inventory: candidate.inventory,
                applicable: candidate.applicable,
            })
            .collect(),
        rejected,
    })
}

/// Escape review text exactly like the plugin render helpers (FEAT-020 D2).
fn escape_review_text(value: &str, context: ReviewTextContext) -> String {
    crate::commands::groups::plugins::render::escape_review_text(value, context)
}

/// Escape a review path exactly like the plugin render helpers (FEAT-020 D2).
fn escape_review_path(path: &Path, context: ReviewTextContext) -> String {
    crate::commands::groups::plugins::render::escape_review_path(path, context)
}

impl CommandPluginContext for PluginAdapter<'_> {
    fn summaries(&self) -> Result<Vec<PluginSummary>, String> {
        let app = self.host.app.borrow();
        let locale = app.ui_locale;
        Ok(app
            .plugin_registry
            .list()
            .iter()
            .map(|plugin| portable_summary(plugin, locale))
            .collect())
    }

    fn detail(&self, selector: &str) -> Result<PluginDetail, String> {
        let app = self.host.app.borrow();
        let locale = app.ui_locale;
        let plugin = app
            .plugin_registry
            .get(selector)
            .ok_or_else(|| format!("no plugin named {selector}"))?;
        let mut detail = portable_detail(plugin, Some(&app.plugin_registry), locale);
        let mut commands: std::collections::BTreeSet<String> =
            detail.commands.into_iter().collect();
        for entry in
            codewhale_engine::extension_host::live_commands_for_plugins(&app.plugin_registry)
        {
            if entry.authority.plugin_id == plugin.id {
                commands.insert(format!("/{}", entry.registration.name.to_ascii_lowercase()));
            }
        }
        detail.commands = commands.into_iter().collect();
        let mut profiles: std::collections::BTreeSet<String> =
            detail.profiles.into_iter().collect();
        for (preset, authority) in
            codewhale_engine::extension_host::native_presets_for_plugins(&app.plugin_registry)
        {
            if authority.plugin_id == plugin.id {
                let label =
                    codewhale_plugins::native_presets::metadata(&app.plugin_registry, &preset)
                        .map(|data| data.name.unwrap_or(data.id))
                        .unwrap_or_else(|| preset.entry.path.clone());
                profiles.insert(label);
            }
        }
        detail.profiles = profiles.into_iter().collect();
        Ok(detail)
    }

    fn registry_diagnostics(&self) -> Vec<PluginDiagnostic> {
        self.host
            .app
            .borrow()
            .plugin_registry
            .diagnostics()
            .iter()
            .map(portable_diagnostic)
            .collect()
    }

    fn validation_is_clean(&self) -> bool {
        self.host.app.borrow().plugin_registry.validation_is_clean()
    }

    fn len(&self) -> usize {
        self.host.app.borrow().plugin_registry.len()
    }

    fn is_empty(&self) -> bool {
        self.host.app.borrow().plugin_registry.is_empty()
    }

    fn reload(&mut self) -> Result<usize, String> {
        let mut app = self.host.app.borrow_mut();
        let workspace = app.workspace.clone();
        app.plugin_registry = app.plugin_registry.rediscover_for_workspace(&workspace);
        app.refresh_skill_cache();
        app.refresh_agent_approved_plugins_notice();
        Ok(app.plugin_registry.len())
    }

    fn reload_nudge(&mut self) -> Option<String> {
        let mut app = self.host.app.borrow_mut();
        let registry = app.plugin_registry.clone();
        codewhale_plugins::plugin_reload_nudge(
            registry.as_ref(),
            &mut app.plugin_reload_nudge_stamp,
        )
        .map(str::to_string)
    }

    fn state_path(&self) -> Option<PathBuf> {
        self.host
            .app
            .borrow()
            .plugin_registry
            .state_path()
            .map(Path::to_path_buf)
    }

    fn suggest(&self, task: &str) -> Result<Vec<PluginSuggestion>, String> {
        let task = task.trim();
        if task.chars().count() < 3 {
            return Err("Usage: /plugin suggest <task of at least 3 characters>".to_string());
        }
        let app = self.host.app.borrow();
        let marketplace = codewhale_plugins::recommend::load_marketplace_candidates(
            app.plugin_registry.state_path(),
        );
        let recommendations = codewhale_plugins::recommend::recommend_plugins_for_task(
            task,
            app.plugin_registry.as_ref(),
            &marketplace,
            codewhale_plugins::recommend::RecommendOptions::default(),
        );
        Ok(recommendations
            .into_iter()
            .map(|recommendation| {
                let description = match &recommendation.source {
                    codewhale_plugins::recommend::PluginMatchSource::Installed { id } => app
                        .plugin_registry
                        .get(id)
                        .and_then(|plugin| plugin.manifest.plugin.description.clone())
                        .filter(|description| !description.trim().is_empty())
                        .unwrap_or_else(|| "No description provided.".to_string()),
                    codewhale_plugins::recommend::PluginMatchSource::Marketplace { catalog_id } => {
                        marketplace
                            .iter()
                            .find(|candidate| {
                                candidate.name.eq_ignore_ascii_case(&recommendation.name)
                                    && candidate.catalog_id.as_str() == catalog_id
                            })
                            .and_then(|candidate| candidate.description.clone())
                            .filter(|description| !description.trim().is_empty())
                            .unwrap_or_else(|| "Catalog plugin.".to_string())
                    }
                };
                let state_label = match &recommendation.source {
                    codewhale_plugins::recommend::PluginMatchSource::Installed { id } => app
                        .plugin_registry
                        .get(id)
                        .map(|plugin| plugin.state_label().to_string())
                        .unwrap_or_else(|| "installed".to_string()),
                    codewhale_plugins::recommend::PluginMatchSource::Marketplace { .. } => {
                        "not installed".to_string()
                    }
                };
                PluginSuggestion {
                    name: recommendation.name.clone(),
                    state_label,
                    description,
                    why: recommendation.matched_terms.clone(),
                    next_step: recommendation.command(),
                }
            })
            .collect())
    }

    fn trust(&mut self, selector: &str, token: &str) -> Result<(), String> {
        let expected = {
            let app = self.host.app.borrow();
            app.plugin_registry
                .get(selector)
                .map(codewhale_plugins::types::LoadedPlugin::review_token)
                .ok_or_else(|| format!("no plugin named {selector}"))?
        };
        if token != expected {
            return Err(
                "Review token does not match this bundle content and capability set; run `/plugin trust <name>` again"
                    .to_string(),
            );
        }
        {
            let mut app = self.host.app.borrow_mut();
            std::sync::Arc::make_mut(&mut app.plugin_registry).trust(selector)?;
            app.refresh_skill_cache();
            app.refresh_agent_approved_plugins_notice();
        }
        Ok(())
    }

    fn enable(&mut self, selector: &str) -> Result<(), String> {
        let needs_review = self
            .host
            .app
            .borrow()
            .plugin_registry
            .get(selector)
            .is_some_and(|plugin| !plugin.trusted());
        if needs_review {
            // Enabling is the natural entry point; open the capability review
            // instead of an opaque denial (matches the legacy handler).
            return Err("plugin requires review before enabling".to_string());
        }
        let mut app = self.host.app.borrow_mut();
        std::sync::Arc::make_mut(&mut app.plugin_registry).enable(selector)?;
        // Rediscover, as install and reload do: an in-place enable keeps the
        // pinned Native selection, so a host plugin enabled after a preset
        // catalog was already active would never be activated.
        let workspace = app.workspace.clone();
        app.plugin_registry = app.plugin_registry.rediscover_for_workspace(&workspace);
        app.refresh_skill_cache();
        app.refresh_agent_approved_plugins_notice();
        Ok(())
    }

    fn restage(&mut self, selector: &str) -> Result<(), String> {
        let mut app = self.host.app.borrow_mut();
        std::sync::Arc::make_mut(&mut app.plugin_registry).restage(selector)?;
        let workspace = app.workspace.clone();
        app.plugin_registry = app.plugin_registry.rediscover_for_workspace(&workspace);
        app.refresh_skill_cache();
        app.refresh_agent_approved_plugins_notice();
        Ok(())
    }

    fn disable(&mut self, selector: &str) -> Result<(), String> {
        let mut app = self.host.app.borrow_mut();
        std::sync::Arc::make_mut(&mut app.plugin_registry).disable(selector)?;
        app.refresh_skill_cache();
        app.refresh_agent_approved_plugins_notice();
        app.active_skill = None;
        app.active_skill_provenance = None;
        Ok(())
    }

    fn revoke_trust(&mut self, selector: &str) -> Result<(), String> {
        let mut app = self.host.app.borrow_mut();
        std::sync::Arc::make_mut(&mut app.plugin_registry).revoke_trust(selector)?;
        app.refresh_skill_cache();
        app.refresh_agent_approved_plugins_notice();
        app.active_skill = None;
        app.active_skill_provenance = None;
        Ok(())
    }

    fn install(
        &mut self,
        source: &str,
        expected_content_hash: Option<&str>,
    ) -> Result<PluginMutationReceipt, String> {
        use codewhale_plugins::install::PluginInstallSource;
        use codewhale_plugins::mutation::{
            PluginMutationContext, PluginMutationOutcome, PluginMutationRequest,
        };

        let plugin_source = PluginInstallSource::parse(source).map_err(|error| {
            format!(
                "Invalid plugin install source `{source}`: {error:#}\n\
                 Expected a local path, github:owner/repo, an HTTPS tarball URL, or builtin:<name>."
            )
        })?;
        let network = plugin_network_policy();
        let expected_content_hash = expected_content_hash.map(str::to_string);
        let expected_for_request = expected_content_hash.clone();
        let mut app = self.host.app.borrow_mut();
        let registry = std::sync::Arc::make_mut(&mut app.plugin_registry);
        let outcome = run_async(async move {
            let ctx = PluginMutationContext {
                network: &network,
                max_size: codewhale_plugins::install::DEFAULT_MAX_SIZE_BYTES,
            };
            let request = match expected_for_request {
                Some(expected_content_hash) => PluginMutationRequest::InstallExact {
                    source: plugin_source,
                    expected_content_hash,
                },
                None => PluginMutationRequest::Install {
                    source: plugin_source,
                },
            };
            codewhale_plugins::mutation::execute(request, &ctx, registry).await
        });
        match outcome {
            Ok(receipt) => {
                let portable = portable_plugin_mutation_receipt(&receipt);
                // Rediscover and refresh the skill cache after any install.
                if matches!(receipt.outcome, PluginMutationOutcome::Installed) {
                    let workspace = app.workspace.clone();
                    app.plugin_registry = app.plugin_registry.rediscover_for_workspace(&workspace);
                    app.refresh_skill_cache();
                    app.refresh_agent_approved_plugins_notice();
                }
                Ok(portable)
            }
            Err(error) => Err(format!("Plugin install failed: {error:#}")),
        }
    }

    fn update(&mut self, selector: &str) -> Result<PluginMutationReceipt, String> {
        use codewhale_plugins::mutation::{
            PluginMutationContext, PluginMutationOutcome, PluginMutationRequest,
        };
        let network = plugin_network_policy();
        let selector_owned = selector.to_string();
        let mut app = self.host.app.borrow_mut();
        let registry = std::sync::Arc::make_mut(&mut app.plugin_registry);
        let outcome = run_async(async move {
            let ctx = PluginMutationContext {
                network: &network,
                max_size: codewhale_plugins::install::DEFAULT_MAX_SIZE_BYTES,
            };
            codewhale_plugins::mutation::execute(
                PluginMutationRequest::Update {
                    selector: selector_owned,
                },
                &ctx,
                registry,
            )
            .await
        });
        match outcome {
            Ok(receipt) => {
                let portable = portable_plugin_mutation_receipt(&receipt);
                if matches!(receipt.outcome, PluginMutationOutcome::Updated) {
                    let workspace = app.workspace.clone();
                    app.plugin_registry = app.plugin_registry.rediscover_for_workspace(&workspace);
                    app.refresh_skill_cache();
                    app.refresh_agent_approved_plugins_notice();
                }
                Ok(portable)
            }
            Err(error) => Err(format!("Plugin update failed: {error:#}")),
        }
    }

    fn uninstall(&mut self, selector: &str) -> Result<PluginMutationReceipt, String> {
        use codewhale_plugins::mutation::{
            PluginMutationContext, PluginMutationOutcome, PluginMutationRequest,
        };
        let network = plugin_network_policy();
        let selector_owned = selector.to_string();
        let mut app = self.host.app.borrow_mut();
        let registry = std::sync::Arc::make_mut(&mut app.plugin_registry);
        let outcome = run_async(async move {
            let ctx = PluginMutationContext {
                network: &network,
                max_size: codewhale_plugins::install::DEFAULT_MAX_SIZE_BYTES,
            };
            codewhale_plugins::mutation::execute(
                PluginMutationRequest::Uninstall {
                    selector: selector_owned,
                },
                &ctx,
                registry,
            )
            .await
        });
        match outcome {
            Ok(receipt) => {
                let portable = portable_plugin_mutation_receipt(&receipt);
                if matches!(receipt.outcome, PluginMutationOutcome::Uninstalled) {
                    let workspace = app.workspace.clone();
                    app.plugin_registry = app.plugin_registry.rediscover_for_workspace(&workspace);
                    app.refresh_skill_cache();
                    app.refresh_agent_approved_plugins_notice();
                    app.active_skill = None;
                    app.active_skill_provenance = None;
                }
                Ok(portable)
            }
            Err(error) => Err(format!("Plugin uninstall failed: {error:#}")),
        }
    }

    fn uninstall_path(&mut self, name: &str, plugins_dir: &Path) -> Result<(), String> {
        // File-level rollback removal for a bundle whose content hash
        // mismatched; no registry resolution, rediscovery, or skill side
        // effects (FEAT-020 D1 — the `codewhale_plugins` call stays host-side).
        let name = name.to_string();
        let plugins_dir = plugins_dir.to_path_buf();
        run_owner_blocking(move || {
            codewhale_plugins::install::uninstall(&name, &plugins_dir)
                .map_err(|error| format!("{error:#}"))
        })
    }

    fn export(&self, selector: &str, target: &Path) -> Result<PluginExportReceipt, String> {
        let (plugin, existing_names, target) = {
            let app = self.host.app.borrow();
            let plugin = app
                .plugin_registry
                .get(selector)
                .ok_or_else(|| format!("no plugin named {selector}"))?
                .clone();
            let existing_names: std::collections::BTreeSet<String> = app
                .plugin_registry
                .list()
                .iter()
                .map(|other| other.name().to_string())
                .filter(|name| name != plugin.name())
                .collect();
            let target = if target.is_absolute() {
                target.to_path_buf()
            } else {
                app.workspace.join(target)
            };
            (plugin, existing_names, target)
        };
        run_owner_blocking(move || {
            codewhale_plugins::export::export_plugin_bundle(&plugin, &target, &existing_names)
                .map(|receipt| portable_export_receipt(&receipt))
                .map_err(|error| format!("Export of `{}` failed: {}", plugin.name(), error))
        })
    }

    fn legacy_scan(&self) -> Result<Option<PluginLegacyScan>, String> {
        let dir = {
            let app = self.host.app.borrow();
            app.legacy_plugin_tools_dir
                .clone()
                .or_else(default_codewhale_tools_dir)
        };
        let Some(dir) = dir else {
            return Ok(None);
        };
        run_owner_blocking(move || {
            if !dir.exists() {
                return Ok(None);
            }
            let discovered = codewhale_engine::tools::plugin::scan_plugin_dir(&dir);
            let diagnostics = discovered
                .iter()
                .filter(|(_, metadata)| metadata.auto_approval_ignored)
                .map(|(path, metadata)| PluginDiagnostic {
                    level: PluginDiagnosticLevel::Warning,
                    code: "script_tool_auto_approval_ignored".to_string(),
                    message: format!(
                        "script tool '{}': {}",
                        metadata.name,
                        codewhale_engine::tools::plugin::AUTO_APPROVAL_UNSUPPORTED
                    ),
                    path: Some(path.clone()),
                })
                .collect();
            let tools = discovered
                .iter()
                .map(|(path, metadata)| portable_legacy_tool(path, metadata))
                .collect();
            Ok(Some(PluginLegacyScan {
                dir,
                tools,
                diagnostics,
            }))
        })
    }

    fn managed_scan(&self, home_override: Option<&Path>) -> Result<PluginManagedScan, String> {
        let home = home_override.map(Path::to_path_buf);
        run_owner_blocking(move || scan_managed_plugins_portable(home.as_deref()))
    }

    fn dsh_preview(
        &self,
        package: &Path,
    ) -> Result<codewhale_command_contract::facets::PluginDshPreview, String> {
        let package = package.to_path_buf();
        let preview = move || {
            let canonical = package
                .canonicalize()
                .map_err(|_| format!("DSH package not found at {}", package.display()))?;
            let (conversion, content_hash) = codewhale_plugins::install::preview_dsh(&canonical)
                .map_err(|error| format!("{error:#}"))?;
            Ok(codewhale_command_contract::facets::PluginDshPreview {
                package_path: canonical,
                plugin_name: conversion.plugin_name,
                source_package: conversion.source_package,
                source_version: conversion.source_version,
                content_hash,
                skills: conversion.skills,
                commands: conversion.commands,
                agents: conversion.agents,
                hooks: conversion.hooks,
                remote_servers: conversion.remote_servers,
                local_servers: conversion.local_servers,
                network_hosts: conversion.network_hosts,
                native_rows: conversion.native_rows,
                requires_node: conversion.requires_node,
                manual_ports: conversion
                    .outcomes
                    .iter()
                    .filter(|outcome| outcome.needs_manual_port())
                    .map(|outcome| {
                        format!(
                            "{} ({}) {}: {}",
                            outcome.row.as_deref().unwrap_or("unlabeled"),
                            outcome.package.as_deref().unwrap_or("unlabeled"),
                            outcome.kind,
                            outcome.reason
                        )
                    })
                    .collect(),
                diagnostics: conversion.diagnostics,
            })
        };
        // Native composition review owns a bounded async process runner. Like
        // the Runtime API and installer, keep the complete filesystem/reviewer
        // operation off the TUI worker before entering that runner.
        if tokio::runtime::Handle::try_current().is_err() {
            return preview();
        }
        #[cfg(test)]
        let ticket = crate::test_support::env_scope_ticket();
        run_async(async move {
            tokio::task::spawn_blocking(move || {
                #[cfg(test)]
                let _membership = crate::test_support::join_env_scope(ticket);
                preview()
            })
            .await
            .map_err(|error| format!("DSH preview task failed: {error}"))?
        })
    }

    fn managed_install(
        &mut self,
        canonical_path: &Path,
        expected_content_hash: &str,
    ) -> Result<PluginMutationReceipt, String> {
        use codewhale_plugins::install::PluginInstallSource;
        use codewhale_plugins::mutation::{
            PluginMutationContext, PluginMutationOutcome, PluginMutationRequest,
        };
        let network = plugin_network_policy();
        let expected_content_hash = expected_content_hash.to_string();
        let path = canonical_path.to_path_buf();
        let mut app = self.host.app.borrow_mut();
        let registry = std::sync::Arc::make_mut(&mut app.plugin_registry);
        let outcome = run_async(async move {
            let ctx = PluginMutationContext {
                network: &network,
                max_size: codewhale_plugins::install::DEFAULT_MAX_SIZE_BYTES,
            };
            codewhale_plugins::mutation::execute(
                PluginMutationRequest::InstallExact {
                    source: PluginInstallSource::LocalPath(path),
                    expected_content_hash,
                },
                &ctx,
                registry,
            )
            .await
        });
        match outcome {
            Ok(receipt) => {
                let portable = portable_plugin_mutation_receipt(&receipt);
                if matches!(receipt.outcome, PluginMutationOutcome::Installed) {
                    let workspace = app.workspace.clone();
                    app.plugin_registry = app.plugin_registry.rediscover_for_workspace(&workspace);
                    app.refresh_skill_cache();
                    app.refresh_agent_approved_plugins_notice();
                }
                Ok(portable)
            }
            Err(error) => Err(format!("Plugin install failed: {error:#}")),
        }
    }

    fn marketplace_state(&self) -> Result<PluginMarketplaceState, String> {
        let (state_path, registry) = {
            let app = self.host.app.borrow();
            (
                app.plugin_registry.state_path().map(Path::to_path_buf),
                std::sync::Arc::clone(&app.plugin_registry),
            )
        };
        run_owner_blocking(move || {
            let store =
                codewhale_plugins::marketplace::store::MarketplaceStore::open(state_path.as_deref())
                    .ok_or_else(|| {
                        "This plugin registry has no persistence store, so marketplace catalogs cannot be saved."
                            .to_string()
                    })?;
            let state = store.load()?;
            let stored = state
                .catalogs()
                .values()
                .map(|entry| portable_marketplace_catalog_with_source(entry, &registry))
                .collect();
            Ok(PluginMarketplaceState {
                official: None,
                stored,
            })
        })
    }

    fn marketplace_add(
        &mut self,
        name: &str,
        path: &Path,
    ) -> Result<PluginMarketplaceAddReceipt, String> {
        let app = self.host.app.borrow();
        let store = codewhale_plugins::marketplace::store::MarketplaceStore::open(
            app.plugin_registry.state_path(),
        )
        .ok_or_else(|| {
            "This plugin registry has no persistence store, so marketplace catalogs cannot be saved."
                .to_string()
        })?;
        let raw_path = path.to_string_lossy();
        let loaded = codewhale_plugins::marketplace::document::load_catalog_document(
            name,
            &app.workspace,
            &raw_path,
        )?;
        let candidate_count = loaded.candidate_count;
        let warning_count = loaded.warning_count;
        let portable_catalog =
            portable_marketplace_catalog_with_source(&loaded.entry, &app.plugin_registry);
        store.add(&loaded.entry.catalog.id.clone(), loaded.entry)?;
        Ok(PluginMarketplaceAddReceipt {
            name: name.to_string(),
            candidate_count,
            warning_count,
            catalog: portable_catalog,
        })
    }

    fn marketplace_remove(&mut self, name: &str) -> Result<bool, String> {
        let app = self.host.app.borrow();
        let store = codewhale_plugins::marketplace::store::MarketplaceStore::open(
            app.plugin_registry.state_path(),
        )
        .ok_or_else(|| {
            "This plugin registry has no persistence store, so marketplace catalogs cannot be saved."
                .to_string()
        })?;
        store.remove(name)
    }

    fn marketplace_install(
        &mut self,
        catalog: &str,
        candidate: &str,
    ) -> Result<PluginMutationReceipt, String> {
        let app = self.host.app.borrow();
        let store = codewhale_plugins::marketplace::store::MarketplaceStore::open(
            app.plugin_registry.state_path(),
        )
        .ok_or_else(|| {
            "This plugin registry has no persistence store, so marketplace catalogs cannot be saved."
                .to_string()
        })?;
        let state = store.load()?;
        let catalog_text = escape_review_text(catalog, ReviewTextContext::InlineCode);
        let candidate_text = escape_review_text(candidate, ReviewTextContext::InlineCode);
        let entry = state.get(catalog).cloned().ok_or_else(|| {
            format!("No marketplace named `{catalog_text}`. Use /plugin marketplace list.")
        })?;
        let candidate_entry = entry.catalog.candidate_by_name(candidate).ok_or_else(|| {
            format!("No candidate `{candidate_text}` in marketplace `{catalog_text}`.")
        })?;
        let spec = match codewhale_plugins::marketplace::document::resolve_candidate_install(
            &entry,
            candidate_entry,
            &app.plugin_registry,
        ) {
            codewhale_plugins::marketplace::document::CatalogInstallResolution::Supported {
                spec,
                ..
            } => spec,
            codewhale_plugins::marketplace::document::CatalogInstallResolution::AlreadyPresent {
                plugin,
                reason,
            } => {
                // Installing a bundle Codewhale ships succeeds as a no-op
                // (B5); any other occupied name stays a refusal.
                if plugin.scope == codewhale_plugins::types::PluginScope::Builtin {
                    return Ok(PluginMutationReceipt {
                        name: plugin.id.as_str().to_string(),
                        path: None,
                        content_hash: Some(plugin.content_hash.clone()),
                        installed_content_hash: None,
                        outcome:
                            codewhale_command_contract::facets::PluginMutationOutcome::NoChange,
                    });
                }
                return Err(escape_review_text(&reason, ReviewTextContext::Prose));
            }
            codewhale_plugins::marketplace::document::CatalogInstallResolution::Unsupported {
                reason,
            } => {
                let localized = key_to_plugin_message_id(&reason)
                    .map(|message_id| tr(app.ui_locale, message_id).into_owned())
                    .unwrap_or(reason);
                return Err(format!(
                    "Candidate `{candidate_text}` cannot be installed by Codewhale: {}",
                    escape_review_text(&localized, ReviewTextContext::Prose)
                ));
            }
            codewhale_plugins::marketplace::document::CatalogInstallResolution::HasErrors {
                diagnostics,
            } => {
                return Err(format!(
                    "Candidate `{candidate_text}` has parse errors and cannot be installed:\n{}",
                    escape_review_text(&diagnostics, ReviewTextContext::Prose)
                ));
            }
        };
        drop(app);
        self.install(&spec, None)
    }

    fn suggestion_dismissals(
        &self,
    ) -> Result<codewhale_command_contract::facets::PluginSuggestionDismissals, String> {
        // Stored lowercase by the CTA, but a hand-edited settings file may not
        // be; fold here so the list matches what suggestions actually skip.
        let persisted: std::collections::BTreeSet<String> =
            codewhale_runtime::settings::Settings::load()
                .map_err(|err| format!("could not read saved plugin dismissals: {err}"))?
                .dismissed_plugin_suggestions
                .iter()
                .map(|name| name.to_ascii_lowercase())
                .collect();
        let app = self.host.app.borrow();
        let session = app
            .plugin_cta
            .dismissed
            .iter()
            .filter(|name| !persisted.contains(*name))
            .cloned()
            .collect();
        Ok(
            codewhale_command_contract::facets::PluginSuggestionDismissals {
                persisted: persisted.into_iter().collect(),
                session,
            },
        )
    }

    fn reset_suggestion_dismissals(&mut self, name: Option<&str>) -> Result<Vec<String>, String> {
        let matches =
            |candidate: &String| name.is_none_or(|target| candidate.eq_ignore_ascii_case(target));
        let mut cleared = std::collections::BTreeSet::new();
        codewhale_runtime::settings::Settings::transact_opt(|settings| {
            let before = settings.dismissed_plugin_suggestions.len();
            settings.dismissed_plugin_suggestions.retain(|candidate| {
                let reset = matches(candidate);
                if reset {
                    cleared.insert(candidate.to_ascii_lowercase());
                }
                !reset
            });
            Ok((settings.dismissed_plugin_suggestions.len() != before).then_some(()))
        })
        .map_err(|err| format!("could not save plugin dismissals: {err}"))?;
        let mut app = self.host.app.borrow_mut();
        app.plugin_cta.dismissed.retain(|candidate| {
            let reset = matches(candidate);
            if reset {
                cleared.insert(candidate.clone());
            }
            !reset
        });
        Ok(cleared.into_iter().collect())
    }
}

/// Resolve the default Codewhale tools directory (mirrors the legacy handler).
fn default_codewhale_tools_dir() -> Option<PathBuf> {
    codewhale_config::codewhale_home()
        .ok()
        .map(|home| home.join("tools"))
}

// ---------------------------------------------------------------------------
// Envelope construction (D1)
// ---------------------------------------------------------------------------

/// Owns twenty-five facet objects sharing one synchronous TUI host proxy.
///
/// Handlers borrow only these adapters. Every method delegates to the real App
/// authority and releases its `RefCell` borrow before returning, so facets can
/// be called sequentially without exposing TUI types across the boundary.
pub(crate) struct CommandContextBundle<'a> {
    session: SessionAdapter<'a>,
    composer: composer::ComposerAdapter<'a>,
    model: ModelAdapter<'a>,
    feedback: core_policy::PolicyAdapter<'a>,
    effort: core_policy::PolicyAdapter<'a>,
    clear: core_policy::PolicyAdapter<'a>,
    provider_routes: ModelAdapter<'a>,
    workflow_review: workflow::WorkflowAdapter<'a>,
    workflow: workflow::WorkflowAdapter<'a>,
    auto_review: workflow::WorkflowAdapter<'a>,
    model_selection: ModelAdapter<'a>,
    cost: CostAdapter<'a>,
    mode_policy: ModePolicyAdapter<'a>,
    system_prompt: SystemPromptAdapter<'a>,
    skills: SkillsAdapter<'a>,
    workspace: WorkspaceAdapter<'a>,
    presentation: PresentationAdapter<'a>,
    media: MediaAdapter<'a>,
    project: ProjectAdapter<'a>,
    memory: MemoryAdapter<'a>,
    skill_group: SkillGroupAdapter<'a>,
    plugin: PluginAdapter<'a>,
    lifecycle: SessionLifecycleAdapter<'a>,
    control: SessionControlAdapter<'a>,
    response_copy: SessionExportAdapter<'a>,
    export: SessionExportAdapter<'a>,
    structcopy: SessionStructcopyAdapter<'a>,
    debug_receipts: DebugOperationsAdapter<'a>,
    debug_change: DebugOperationsAdapter<'a>,
    debug_history: DebugOperationsAdapter<'a>,
    debug_diff: DebugOperationsAdapter<'a>,
    debug_undo: DebugOperationsAdapter<'a>,
    debug_diagnostics: DebugDiagnosticsAdapter<'a>,
    permissions: PermissionsAdapter<'a>,
    config_status: ConfigStatusAdapter<'a>,
    config: ConfigAdapter<'a>,
    pet: PetAdapter<'a>,
    trust: TrustAdapter<'a>,
    login: LoginAdapter<'a>,
    work_surface: WorkSurfaceAdapter<'a>,
    navigation: NavigationAdapter<'a>,
    voice_input: VoiceInputAdapter<'a>,
    fleet: FleetAdapter<'a>,
    lane: LaneAdapter<'a>,
    constitution: constitution::ConstitutionAdapter<'a>,
    hooks: hooks::HooksAdapter<'a>,
}

impl<'a> CommandContextBundle<'a> {
    /// Expose exactly the capabilities declared by the command registration.
    pub(crate) fn contexts(&mut self, capabilities: CommandCapabilities) -> CommandContexts<'_> {
        let mut contexts = CommandContexts::empty();
        if capabilities.contains(CommandCapabilities::SESSION) {
            contexts = contexts.with_session(&mut self.session);
        }
        if capabilities.contains(CommandCapabilities::PROVIDER_ROUTES) {
            contexts = contexts.with_provider_routes(&mut self.provider_routes);
        }
        if capabilities.contains(CommandCapabilities::FEEDBACK) {
            contexts = contexts.with_feedback(&mut self.feedback);
        }
        if capabilities.contains(CommandCapabilities::EFFORT) {
            contexts = contexts.with_effort(&mut self.effort);
        }
        if capabilities.contains(CommandCapabilities::CLEAR) {
            contexts = contexts.with_clear(&mut self.clear);
        }
        if capabilities.contains(CommandCapabilities::WORKFLOW_REVIEW) {
            contexts = contexts.with_workflow_review(&self.workflow_review);
        }
        if capabilities.contains(CommandCapabilities::WORKFLOW_CONTROL) {
            contexts = contexts.with_workflow(&mut self.workflow);
        }
        if capabilities.contains(CommandCapabilities::AUTO_REVIEW) {
            contexts = contexts.with_auto_review(&mut self.auto_review);
        }
        if capabilities.contains(CommandCapabilities::MODEL_SELECTION) {
            contexts = contexts.with_model_selection(&mut self.model_selection);
        }
        if capabilities.contains(CommandCapabilities::MODEL) {
            contexts = contexts.with_model(&mut self.model);
        }
        if capabilities.contains(CommandCapabilities::COST) {
            contexts = contexts.with_cost(&mut self.cost);
        }
        if capabilities.contains(CommandCapabilities::MODE_POLICY) {
            contexts = contexts.with_mode_policy(&mut self.mode_policy);
        }
        if capabilities.contains(CommandCapabilities::SYSTEM_PROMPT) {
            contexts = contexts.with_system_prompt(&mut self.system_prompt);
        }
        if capabilities.contains(CommandCapabilities::SKILLS) {
            contexts = contexts.with_skills(&mut self.skills);
        }
        if capabilities.contains(CommandCapabilities::WORKSPACE) {
            contexts = contexts.with_workspace(&mut self.workspace);
        }
        if capabilities.contains(CommandCapabilities::PRESENTATION) {
            contexts = contexts.with_presentation(&mut self.presentation);
        }
        if capabilities.contains(CommandCapabilities::MEDIA) {
            contexts = contexts.with_media(&mut self.media);
        }
        if capabilities.contains(CommandCapabilities::MEMORY) {
            contexts = contexts.with_memory(&mut self.memory);
        }
        if capabilities.contains(CommandCapabilities::PROJECT) {
            contexts = contexts.with_project(&mut self.project);
        }
        if capabilities.contains(CommandCapabilities::SKILL_GROUP) {
            contexts = contexts.with_skill_group(&mut self.skill_group);
        }
        if capabilities.contains(CommandCapabilities::PLUGIN) {
            contexts = contexts.with_plugin(&mut self.plugin);
        }
        if capabilities.contains(CommandCapabilities::SESSION_LIFECYCLE) {
            contexts = contexts.with_lifecycle(&mut self.lifecycle);
        }
        if capabilities.contains(CommandCapabilities::SESSION_CONTROL) {
            contexts = contexts.with_control(&mut self.control);
        }
        if capabilities.contains(CommandCapabilities::SESSION_STRUCTCOPY) {
            contexts = contexts.with_structcopy(&mut self.structcopy);
        }
        if capabilities.contains(CommandCapabilities::RESPONSE_COPY) {
            contexts = contexts.with_response_copy(&mut self.response_copy);
        }
        if capabilities.contains(CommandCapabilities::SESSION_EXPORT) {
            contexts = contexts.with_export(&mut self.export);
        }
        if capabilities.contains(CommandCapabilities::DEBUG_RECEIPTS) {
            contexts = contexts.with_debug_receipts(&mut self.debug_receipts);
        }
        if capabilities.contains(CommandCapabilities::DEBUG_CHANGE) {
            contexts = contexts.with_debug_change(&mut self.debug_change);
        }
        if capabilities.contains(CommandCapabilities::DEBUG_HISTORY) {
            contexts = contexts.with_debug_history(&mut self.debug_history);
        }
        if capabilities.contains(CommandCapabilities::DEBUG_DIFF) {
            contexts = contexts.with_debug_diff(&mut self.debug_diff);
        }
        if capabilities.contains(CommandCapabilities::DEBUG_UNDO) {
            contexts = contexts.with_debug_undo(&mut self.debug_undo);
        }
        if capabilities.contains(CommandCapabilities::DEBUG_DIAGNOSTICS) {
            contexts = contexts.with_debug_diagnostics(&mut self.debug_diagnostics);
        }
        if capabilities.contains(CommandCapabilities::PERMISSIONS) {
            contexts = contexts.with_permissions(&mut self.permissions);
        }
        if capabilities.contains(CommandCapabilities::CONFIG_STATUS) {
            contexts = contexts.with_config_status(&mut self.config_status);
        }
        if capabilities.contains(CommandCapabilities::CONFIG) {
            contexts = contexts.with_config(&mut self.config);
        }
        if capabilities.contains(CommandCapabilities::PET) {
            contexts = contexts.with_pet(&mut self.pet);
        }
        if capabilities.contains(CommandCapabilities::TRUST) {
            contexts = contexts.with_trust(&mut self.trust);
        }
        if capabilities.contains(CommandCapabilities::LOGIN) {
            contexts = contexts.with_login(&mut self.login);
        }
        if capabilities.contains(CommandCapabilities::WORK_SURFACE) {
            contexts = contexts.with_work_surface(&mut self.work_surface);
        }
        if capabilities.contains(CommandCapabilities::COMPOSER) {
            contexts = contexts.with_composer(&mut self.composer);
        }
        if capabilities.contains(CommandCapabilities::NAVIGATION) {
            contexts = contexts.with_navigation(&mut self.navigation);
        }
        if capabilities.contains(CommandCapabilities::VOICE_INPUT) {
            contexts = contexts.with_voice_input(&mut self.voice_input);
        }
        if capabilities.contains(CommandCapabilities::FLEET) {
            contexts = contexts.with_fleet(&mut self.fleet);
        }
        if capabilities.contains(CommandCapabilities::LANE) {
            contexts = contexts.with_lane(&mut self.lane);
        }
        if capabilities.contains(CommandCapabilities::CONSTITUTION) {
            contexts = contexts.with_constitution(&mut self.constitution);
        }
        if capabilities.contains(CommandCapabilities::HOOKS) {
            contexts = contexts.with_hooks(&mut self.hooks);
        }
        contexts
    }

    /// Test-only: consume the bundle into independent facet parts.
    #[cfg(test)]
    pub(crate) fn parts(&mut self) -> ContextParts<'_> {
        let all_test_capabilities = CommandCapabilities::SESSION
            .union(CommandCapabilities::MODEL)
            .union(CommandCapabilities::COST)
            .union(CommandCapabilities::MODE_POLICY)
            .union(CommandCapabilities::SYSTEM_PROMPT)
            .union(CommandCapabilities::SKILLS)
            .union(CommandCapabilities::WORKSPACE)
            .union(CommandCapabilities::PRESENTATION)
            .union(CommandCapabilities::MEDIA)
            .union(CommandCapabilities::MEMORY)
            .union(CommandCapabilities::PROJECT)
            .union(CommandCapabilities::SKILL_GROUP)
            .union(CommandCapabilities::PLUGIN)
            .union(CommandCapabilities::SESSION_LIFECYCLE)
            .union(CommandCapabilities::SESSION_CONTROL)
            .union(CommandCapabilities::SESSION_EXPORT)
            .union(CommandCapabilities::SESSION_STRUCTCOPY)
            .union(CommandCapabilities::DEBUG_RECEIPTS)
            .union(CommandCapabilities::DEBUG_CHANGE)
            .union(CommandCapabilities::DEBUG_HISTORY)
            .union(CommandCapabilities::DEBUG_DIFF)
            .union(CommandCapabilities::DEBUG_UNDO)
            .union(CommandCapabilities::DEBUG_DIAGNOSTICS)
            .union(CommandCapabilities::PERMISSIONS)
            .union(CommandCapabilities::CONFIG_STATUS)
            .union(CommandCapabilities::CONFIG)
            .union(CommandCapabilities::PET)
            .union(CommandCapabilities::TRUST)
            .union(CommandCapabilities::LOGIN)
            .union(CommandCapabilities::WORK_SURFACE)
            .union(CommandCapabilities::NAVIGATION)
            .union(CommandCapabilities::VOICE_INPUT);
        self.contexts(all_test_capabilities).into_parts()
    }
}

impl App {
    /// Build an App-free capability envelope backed by authoritative TUI
    /// operations. The shared proxy is synchronous and local to one dispatch.
    #[cfg(test)]
    pub(crate) fn command_contexts(&mut self) -> CommandContextBundle<'_> {
        self.command_contexts_with_config(None)
    }

    pub(crate) fn command_contexts_with_config<'a>(
        &'a mut self,
        config: Option<&'a codewhale_runtime::config::Config>,
    ) -> CommandContextBundle<'a> {
        let host = Rc::new(CommandHost {
            app: RefCell::new(self),
            config,
        });
        CommandContextBundle {
            session: SessionAdapter { host: host.clone() },
            composer: composer::ComposerAdapter { host: host.clone() },
            model: ModelAdapter { host: host.clone() },
            feedback: core_policy::PolicyAdapter { host: host.clone() },
            effort: core_policy::PolicyAdapter { host: host.clone() },
            clear: core_policy::PolicyAdapter { host: host.clone() },
            provider_routes: ModelAdapter { host: host.clone() },
            workflow_review: workflow::WorkflowAdapter { host: host.clone() },
            workflow: workflow::WorkflowAdapter { host: host.clone() },
            auto_review: workflow::WorkflowAdapter { host: host.clone() },
            model_selection: ModelAdapter { host: host.clone() },
            cost: CostAdapter { host: host.clone() },
            mode_policy: ModePolicyAdapter { host: host.clone() },
            system_prompt: SystemPromptAdapter { host: host.clone() },
            skills: SkillsAdapter { host: host.clone() },
            workspace: WorkspaceAdapter { host: host.clone() },
            presentation: PresentationAdapter { host: host.clone() },
            media: MediaAdapter { host: host.clone() },
            project: ProjectAdapter { host: host.clone() },
            memory: MemoryAdapter { host: host.clone() },
            skill_group: SkillGroupAdapter { host: host.clone() },
            plugin: PluginAdapter { host: host.clone() },
            lifecycle: SessionLifecycleAdapter { host: host.clone() },
            control: SessionControlAdapter { host: host.clone() },
            response_copy: SessionExportAdapter { host: host.clone() },
            export: SessionExportAdapter { host: host.clone() },
            structcopy: SessionStructcopyAdapter { host: host.clone() },
            debug_receipts: DebugOperationsAdapter { host: host.clone() },
            debug_change: DebugOperationsAdapter { host: host.clone() },
            debug_history: DebugOperationsAdapter { host: host.clone() },
            debug_diff: DebugOperationsAdapter { host: host.clone() },
            debug_undo: DebugOperationsAdapter { host: host.clone() },
            debug_diagnostics: DebugDiagnosticsAdapter { host: host.clone() },
            permissions: PermissionsAdapter { host: host.clone() },
            config_status: ConfigStatusAdapter { host: host.clone() },
            config: ConfigAdapter { host: host.clone() },
            pet: PetAdapter { host: host.clone() },
            trust: TrustAdapter { host: host.clone() },
            login: LoginAdapter { host: host.clone() },
            work_surface: WorkSurfaceAdapter { host: host.clone() },
            navigation: NavigationAdapter { host: host.clone() },
            voice_input: VoiceInputAdapter { host: host.clone() },
            fleet: FleetAdapter { host: host.clone() },
            lane: LaneAdapter { host: host.clone() },
            constitution: constitution::ConstitutionAdapter { host: host.clone() },
            hooks: hooks::HooksAdapter { host },
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use codewhale_localization::Locale;
    use codewhale_models::Role;
    use tempfile::TempDir;

    fn test_app() -> App {
        crate::tui::test_support::test_app_with_options(crate::tui::test_support::test_tui_options(
            PathBuf::from("."),
        ))
    }

    #[test]
    fn skill_registry_sync_without_home_refuses_before_the_network_bridge() {
        // No Tokio runtime is present: entering run_async would panic rather
        // than downloading a registry into an undiscoverable temporary root.
        let result = sync_registry_to_cache(None);
        assert_eq!(
            result.unwrap_err(),
            "global skill mutations require a home directory"
        );
    }

    /// A 1x1 PNG for media adapter tests.
    const PNG_1X1: &[u8] = &[
        0x89, 0x50, 0x4e, 0x47, 0x0d, 0x0a, 0x1a, 0x0a, 0x00, 0x00, 0x00, 0x0d, 0x49, 0x48, 0x44,
        0x52, 0x00, 0x00, 0x00, 0x01, 0x00, 0x00, 0x00, 0x01, 0x08, 0x06, 0x00, 0x00, 0x00, 0x1f,
        0x15, 0xc4, 0x89, 0x00, 0x00, 0x00, 0x0a, 0x49, 0x44, 0x41, 0x54, 0x78, 0x9c, 0x63, 0x00,
        0x01, 0x00, 0x00, 0x05, 0x00, 0x01, 0x0d, 0x0a, 0x2d, 0xb4, 0x00, 0x00, 0x00, 0x00, 0x49,
        0x45, 0x4e, 0x44, 0xae, 0x42, 0x60, 0x82,
    ];

    #[test]
    fn pending_groups_is_sorted_unique_and_matches_checked_in_frontier() {
        let mut sorted = PENDING_GROUPS.to_vec();
        sorted.sort_unstable();
        assert_eq!(PENDING_GROUPS, sorted.as_slice(), "frontier must be sorted");
        let unique: std::collections::BTreeSet<&str> = PENDING_GROUPS.iter().copied().collect();
        assert_eq!(
            unique.len(),
            PENDING_GROUPS.len(),
            "frontier must be unique"
        );

        let topology: serde_json::Value = serde_json::from_str(include_str!(
            "../../../../scripts/command-migration-topology.json"
        ))
        .expect("checked-in topology must be valid JSON");
        let frontier = topology["frontier"]
            .as_array()
            .expect("topology frontier")
            .iter()
            .map(|entry| entry.as_str().expect("string frontier entry"))
            .collect::<Vec<_>>();
        assert_eq!(PENDING_GROUPS, frontier.as_slice());
    }

    #[test]
    fn boundary_mappings_cover_every_variant() {
        for mode in [AppMode::Agent, AppMode::Plan] {
            let command = to_command_mode(mode);
            assert_eq!(from_command_mode(command), mode);
        }
        for approval in [
            ApprovalMode::Auto,
            ApprovalMode::Bypass,
            ApprovalMode::Suggest,
            ApprovalMode::Never,
        ] {
            let _ = to_command_approval(approval);
        }
        for currency in [CostCurrency::Usd, CostCurrency::Cny] {
            let command = to_command_currency(currency);
            assert_eq!(from_command_currency(command), currency);
        }
    }

    #[test]
    fn key_to_message_id_resolves_convention_keys_and_rejects_unknown() {
        assert_eq!(
            key_to_message_id("cmd_balance_description"),
            Some(MessageId::CmdBalanceDescription)
        );
        assert_eq!(
            key_to_message_id("cmd_voice_control_description"),
            Some(MessageId::CmdVoiceControlDescription)
        );
        assert_eq!(key_to_message_id("cmd_nonexistent_description"), None);
        assert_eq!(key_to_message_id(""), None);
    }

    #[test]
    fn cost_adapter_delegates_totals_high_water_and_route_receipt_to_app() {
        let mut app = test_app();
        app.cost_currency = CostCurrency::Usd;
        {
            let mut bundle = app.command_contexts();
            let mut parts = bundle.parts();
            let cost = parts.cost.as_mut().expect("cost facet");
            cost.accrue_cost_estimate(3.0, CommandCurrency::Usd);
            cost.record_turn_cost(
                4.0,
                CommandCurrency::Cny,
                Some("provider=deepseek model=x".to_string()),
            );
            assert_eq!(cost.session_cost_for_currency(CommandCurrency::Usd), 3.0);
            assert_eq!(cost.session_cost_for_currency(CommandCurrency::Cny), 4.0);
        }
        assert_eq!(app.session_cost_for_currency(CostCurrency::Usd), 3.0);
        assert_eq!(app.session_cost_for_currency(CostCurrency::Cny), 4.0);
        assert_eq!(
            app.displayed_session_cost_for_currency(CostCurrency::Usd),
            3.0
        );
        assert!(
            app.session
                .cost_route_receipts
                .contains("provider=deepseek model=x")
        );
    }

    #[test]
    fn session_adapter_delegates_message_and_queue_operations_to_app() {
        let mut app = test_app();
        app.current_session_id = Some("s1".to_string());
        app.session.total_tokens = 42;
        app.queue_message(crate::tui::app::QueuedMessage {
            display: "q".to_string(),
            skill_instruction: None,
            fleet_coordination: false,
            skill_provenance: None,
            extension_command: None,
            approved_plan: None,
            owner_input: false,
            history_echoed: false,
            submit_rewrite: None,
        });
        {
            let mut bundle = app.command_contexts();
            let mut parts = bundle.parts();
            let session = parts.session.as_mut().expect("session facet");
            assert_eq!(session.session_id().as_deref(), Some("s1"));
            session.add_message(Message {
                role: Role::User,
                content: vec![],
            });
            assert_eq!(session.api_messages().len(), 1);
            assert_eq!(session.queued_message_count(), 1);
            assert!(session.remove_queued_message(0).is_ok());
            assert!(session.remove_queued_message(5).is_err());
            assert_eq!(session.total_tokens(), 42);
        }
        assert_eq!(app.api_messages.len(), 1);
        assert_eq!(app.queued_message_count(), 0);
    }

    #[test]
    fn model_adapter_delegates_selection_and_route_invalidation_to_app() {
        let mut app = test_app();
        app.last_effective_model = Some("stale-model".to_string());
        let config = codewhale_runtime::config::Config::default();
        {
            let mut bundle = app.command_contexts_with_config(Some(&config));
            let mut parts = bundle.parts();
            let model = parts.model.as_mut().expect("model facet");
            model.set_model_selection("auto".to_string(), Some(to_provider_id("deepseek")));
            assert!(model.auto_model());
            assert_eq!(model.current_model(), "auto");
            assert_eq!(
                model.provider_identity().map(|id| id.0).as_deref(),
                Some("deepseek")
            );
        }
        assert!(app.last_effective_model.is_none());
        assert_eq!(app.provider_identity_for_persistence(), "deepseek");
    }

    #[test]
    fn model_adapter_admits_cross_provider_and_case_distinct_custom_routes_from_borrowed_config() {
        use codewhale_runtime::config::{Config, ProviderConfig, ProvidersConfig};
        let config = {
            let __cw_config_init_0_0 = Some("openai".to_string());
            let __cw_config_init_0_1 = Some(ProvidersConfig {
                custom: [
                    ("CustomA".to_string(), "http://127.0.0.1:4111/v1"),
                    ("customa".to_string(), "http://127.0.0.1:4222/v1"),
                ]
                .into_iter()
                .map(|(key, endpoint)| {
                    (
                        key,
                        ProviderConfig {
                            kind: Some("openai-compatible".to_string()),
                            base_url: Some(endpoint.to_string()),
                            ..Default::default()
                        },
                    )
                })
                .collect(),
                ..Default::default()
            });
            let mut __cw_config_init_0_value: Config = Config::default();
            __cw_config_init_0_value.provider = __cw_config_init_0_0;
            __cw_config_init_0_value.providers = __cw_config_init_0_1;
            __cw_config_init_0_value
        };
        let mut app = test_app();
        app.set_provider_identity_record(config.active_provider_identity().unwrap());
        for (key, model) in [
            ("CustomA", "private-a"),
            ("customa", "private-b"),
            ("openai", "gpt-5.5"),
        ] {
            {
                let mut bundle = app.command_contexts_with_config(Some(&config));
                let mut parts = bundle.parts();
                parts
                    .model
                    .as_mut()
                    .unwrap()
                    .set_model_selection(model.to_string(), Some(to_provider_id(key)));
            }
            assert_eq!(
                app.admitted_provider_identity().unwrap(),
                &config.resolve_provider_identity(key).unwrap()
            );
            assert_eq!(app.provider_identity_for_persistence(), key);
            assert_eq!(app.model, model);
        }
        // Exact keys do not inherit a same-kind sibling or a generic custom route.
        for refused in ["CUSTOMA", "custom", "antigravity"] {
            let captured = app.admitted_provider_identity().unwrap().clone();
            {
                let mut bundle = app.command_contexts_with_config(Some(&config));
                let mut parts = bundle.parts();
                parts.model.as_mut().unwrap().set_model_selection(
                    "must-not-apply".to_string(),
                    Some(to_provider_id(refused)),
                );
            }
            assert_eq!(app.admitted_provider_identity().unwrap(), &captured);
            assert_eq!(app.model, "gpt-5.5");
        }
    }

    #[test]
    fn model_adapter_without_active_config_refuses_before_route_or_model_mutation() {
        let mut app = test_app();
        let model = app.model.clone();
        let captured = app.admitted_provider_identity().unwrap().clone();
        app.last_effective_model = Some("captured-live-route".to_string());
        {
            let mut bundle = app.command_contexts();
            let mut parts = bundle.parts();
            let facet = parts.model.as_mut().unwrap();
            facet.set_model_selection("must-not-apply".to_string(), Some(to_provider_id("openai")));
            facet.set_model_selection("must-not-apply".to_string(), None);
        }
        assert_eq!(app.model, model);
        assert_eq!(app.admitted_provider_identity().unwrap(), &captured);
        assert_eq!(
            app.last_effective_model.as_deref(),
            Some("captured-live-route")
        );
    }

    #[test]
    fn mode_policy_adapter_delegates_mode_and_shell_policy_to_app() {
        let mut app = test_app();
        app.set_agent_shell_access(false);
        {
            let mut bundle = app.command_contexts();
            let mut parts = bundle.parts();
            let policy = parts.mode_policy.as_mut().expect("mode facet");
            policy.set_mode(CommandMode::Plan);
            policy.set_shell_access(true);
            assert!(!policy.allow_shell(), "Plan stays read-only");
            assert_eq!(policy.mode(), CommandMode::Plan);
        }
        assert_eq!(
            app.mode,
            AppMode::Plan,
            "adapter delegates to App authority"
        );
        assert!(!app.allow_shell, "Plan ignores a shell grant");
        {
            let mut bundle = app.command_contexts();
            let mut parts = bundle.parts();
            let policy = parts.mode_policy.as_mut().expect("mode facet");
            policy.set_mode(CommandMode::Agent);
            policy.set_shell_access(true);
            assert!(policy.allow_shell(), "Work uses the shell baseline");
        }
        assert_eq!(app.mode, AppMode::Agent);
        assert!(app.allow_shell);
    }

    #[test]
    fn system_prompt_adapter_returns_owned_prompt() {
        let mut app = test_app();
        app.system_prompt = Some(SystemPrompt::Text("system".to_string()));
        let mut bundle = app.command_contexts();
        let parts = bundle.parts();
        assert!(
            parts
                .system_prompt
                .expect("system prompt facet")
                .system_prompt()
                .is_some()
        );
    }

    #[test]
    fn workspace_adapter_returns_path_and_snapshot() {
        let mut app = test_app();
        let expected = app.workspace.clone();
        let mut bundle = app.command_contexts();
        let parts = bundle.parts();
        let workspace = parts.workspace.expect("workspace facet");
        assert_eq!(workspace.workspace(), expected);
        assert!(workspace.work_state_snapshot().is_ok());
    }

    #[test]
    fn envelope_exposes_all_facets_without_app_in_handler_surface() {
        let mut app = test_app();
        let mut bundle = app.command_contexts();
        let parts = bundle.parts();
        assert!(parts.session.is_some());
        assert!(parts.model.is_some());
        assert!(parts.cost.is_some());
        assert!(parts.mode_policy.is_some());
        assert!(parts.system_prompt.is_some());
        assert!(parts.skills.is_some());
        assert!(parts.workspace.is_some());
        assert!(parts.presentation.is_some());
        assert!(parts.media.is_some());
    }

    #[test]
    fn diagnostics_envelope_exposes_only_declared_authority() {
        let mut harness =
            crate::commands::debug_diagnostics_test_support::DiagnosticsHarness::new();
        let mut bundle = harness.app.command_contexts();
        let parts = bundle
            .contexts(CommandCapabilities::DEBUG_DIAGNOSTICS)
            .into_parts();
        assert!(parts.debug_diagnostics.is_some());
        for (name, present) in [
            ("session", parts.session.is_some()),
            ("model", parts.model.is_some()),
            ("cost", parts.cost.is_some()),
            ("mode_policy", parts.mode_policy.is_some()),
            ("system_prompt", parts.system_prompt.is_some()),
            ("skills", parts.skills.is_some()),
            ("workspace", parts.workspace.is_some()),
            ("presentation", parts.presentation.is_some()),
            ("media", parts.media.is_some()),
            ("memory", parts.memory.is_some()),
            ("project", parts.project.is_some()),
            ("skill_group", parts.skill_group.is_some()),
            ("plugin", parts.plugin.is_some()),
            ("lifecycle", parts.lifecycle.is_some()),
            ("control", parts.control.is_some()),
            ("export", parts.export.is_some()),
        ] {
            assert!(
                !present,
                "{name} must not be exposed to diagnostics-only commands"
            );
        }
        let parts = bundle.contexts(CommandCapabilities::NONE).into_parts();
        assert!(parts.debug_diagnostics.is_none());
    }

    #[test]
    fn diagnostics_adapter_projects_host_balance_system_and_optional_usage() {
        let mut harness =
            crate::commands::debug_diagnostics_test_support::DiagnosticsHarness::new();
        harness.app.system_prompt = Some(SystemPrompt::Text("policy".to_string()));
        harness.app.session.last_prompt_tokens = None;
        harness.app.session.last_completion_tokens = Some(0);
        let expected_provider = harness
            .app
            .api_provider
            .provider()
            .display_name()
            .to_string();
        let expected_support =
            codewhale_runtime::config::provider_has_balance_api(harness.app.api_provider);
        let mut bundle = harness.app.command_contexts();
        let mut parts = bundle
            .contexts(CommandCapabilities::DEBUG_DIAGNOSTICS)
            .into_parts();
        let diagnostics = parts
            .debug_diagnostics
            .as_mut()
            .expect("declared diagnostics");
        let balance = diagnostics.balance_projection();
        assert_eq!(balance.provider_display_name, expected_provider);
        assert_eq!(balance.supports_balance_api, expected_support);
        let system = diagnostics.system_projection();
        assert_eq!(
            system.prompt,
            codewhale_command_contract::facets::DebugSystemPrompt::Text("policy".into())
        );
        let usage = diagnostics.token_projection();
        assert_eq!(usage.last_input, None);
        assert_eq!(usage.last_output, Some(0));
        assert_eq!(usage.cost, diagnostics.cost_projection());
        assert!(diagnostics.tool_snapshot().is_none());
        assert!(diagnostics.cache_telemetry().history.is_empty());
    }

    #[test]
    fn diagnostics_adapter_cost_and_cache_telemetry_preserve_real_distinctions() {
        let mut harness =
            crate::commands::debug_diagnostics_test_support::DiagnosticsHarness::new();
        let app = &mut harness.app;
        app.session.cost_priced_turns = 1;
        app.accrue_session_cost_estimate(codewhale_engine::pricing::CostEstimate {
            usd: 0.05,
            cny: 0.0,
        });
        app.accrue_subagent_cost_estimate(codewhale_engine::pricing::CostEstimate {
            usd: 0.02,
            cny: 0.0,
        });
        app.session.displayed_cost_high_water = 0.10;
        app.push_turn_cache_record(crate::tui::app::TurnCacheRecord {
            provider: None,
            provider_identity: None,
            model: None,
            auto_model: false,
            input_tokens: 120,
            output_tokens: 0,
            cache_hit_tokens: Some(0),
            cache_miss_tokens: None,
            cache_write_tokens: None,
            reasoning_tokens: None,
            reasoning_replay_tokens: None,
            cost_audit: None,
            recorded_at: std::time::Instant::now(),
        });
        let expected_total =
            app.displayed_session_cost_for_currency(codewhale_config::pricing::CostCurrency::Usd);
        let mut bundle = app.command_contexts();
        let mut parts = bundle
            .contexts(CommandCapabilities::DEBUG_DIAGNOSTICS)
            .into_parts();
        let diagnostic = parts.debug_diagnostics.as_mut().unwrap();
        let cost = diagnostic.cost_projection();
        assert_eq!(cost.parent_turns, 0.05);
        assert_eq!(cost.subagents, 0.02);
        assert!(cost.display_floor > 0.0);
        assert_eq!(
            cost.parent_turns + cost.subagents + cost.display_floor,
            expected_total
        );
        let telemetry = diagnostic.cache_telemetry();
        assert_eq!(telemetry.history.len(), 1);
        let turn = &telemetry.history[0];
        assert_eq!(
            turn.cache_hit_tokens,
            Some(0),
            "reported zero is not missing telemetry"
        );
        assert_eq!(turn.cache_miss_tokens, None);
        assert_eq!(turn.priced_amount, None, "no audit is not priced zero");
        assert_eq!(turn.priced_cache_miss, 120);
        assert!(turn.age_seconds < 3);
        assert!(
            diagnostic.tool_snapshot().is_none(),
            "no request differs from an empty catalog"
        );
    }

    #[test]
    fn diagnostics_adapter_limits_sensitive_content_to_declared_operations() {
        let mut harness =
            crate::commands::debug_diagnostics_test_support::DiagnosticsHarness::new();
        let secret = "DIAGNOSTICS-PRIVATE-SYSTEM-SENTINEL";
        harness.app.system_prompt = Some(SystemPrompt::Text(secret.into()));
        let mut bundle = harness.app.command_contexts();
        let mut parts = bundle
            .contexts(CommandCapabilities::DEBUG_DIAGNOSTICS)
            .into_parts();
        let diagnostics = parts.debug_diagnostics.as_mut().unwrap();
        for public_projection in [
            format!("{:?}", diagnostics.balance_projection()),
            format!("{:?}", diagnostics.cost_projection()),
            format!("{:?}", diagnostics.token_projection()),
            format!("{:?}", diagnostics.cache_telemetry()),
        ] {
            assert!(
                !public_projection.contains(secret),
                "unrelated operation must not include the prompt"
            );
        }
        let system = diagnostics.system_projection();
        assert_eq!(
            system.prompt,
            codewhale_command_contract::facets::DebugSystemPrompt::Text(secret.into())
        );
        assert!(
            serde_json::to_string(&diagnostics.prompt_context())
                .unwrap()
                .contains(secret)
        );
    }

    #[test]
    fn diagnostics_adapter_retains_full_tool_snapshot_schema() {
        let mut harness =
            crate::commands::debug_diagnostics_test_support::DiagnosticsHarness::new();
        let snapshot =
            codewhale_engine::tool_inspection::ToolInspectionSnapshot::from_prepared_request(
                "turn-1",
                2,
                Some(&[]),
            );
        harness.app.session.last_tool_request_snapshot = Some(snapshot.clone());
        let mut bundle = harness.app.command_contexts();
        let mut parts = bundle
            .contexts(CommandCapabilities::DEBUG_DIAGNOSTICS)
            .into_parts();
        let projected = parts
            .debug_diagnostics
            .as_mut()
            .unwrap()
            .tool_snapshot()
            .unwrap();
        assert_eq!(
            serde_json::to_value(&projected).unwrap(),
            serde_json::to_value(&snapshot).unwrap()
        );
        assert_eq!(projected.tool_count, 0);
    }

    #[test]
    fn diagnostics_adapter_projects_full_context_and_prepared_tool_json() {
        let mut harness =
            crate::commands::debug_diagnostics_test_support::DiagnosticsHarness::new();
        harness.app.system_prompt = Some(SystemPrompt::Text("source-map policy".into()));
        let tool = codewhale_models::Tool {
            tool_type: Some("function".into()),
            name: "search".into(),
            description: "Find records".into(),
            input_schema: serde_json::json!({"type":"object","properties":{"q":{"type":"string"}}}),
            allowed_callers: Some(vec!["assistant".into()]),
            defer_loading: Some(false),
            input_examples: None,
            strict: Some(true),
            cache_control: None,
        };
        harness.app.session.last_tool_catalog = Some(vec![tool.clone()]);
        let original_context = crate::context_report::build_prompt_context(&harness.app);
        let original_snapshot =
            codewhale_engine::tool_inspection::ToolInspectionSnapshot::from_prepared_request(
                "turn",
                3,
                Some(&[tool]),
            );
        harness.app.session.last_tool_request_snapshot = Some(original_snapshot.clone());
        let mut bundle = harness.app.command_contexts();
        let mut parts = bundle
            .contexts(CommandCapabilities::DEBUG_DIAGNOSTICS)
            .into_parts();
        let diagnostics = parts.debug_diagnostics.as_mut().unwrap();
        let projected_context = diagnostics.prompt_context();
        let actual = crate::commands::debug_diagnostics_test_support::normalize_generated_at(
            &serde_json::to_string_pretty(&projected_context).unwrap(),
        );
        let expected = crate::commands::debug_diagnostics_test_support::normalize_generated_at(
            &serde_json::to_string_pretty(&original_context).unwrap(),
        );
        assert_eq!(projected_context.tools.len(), 1);
        assert_eq!(projected_context.tools[0].name, "search");
        assert_eq!(
            actual, expected,
            "projection retains the full ordered prompt JSON"
        );
        let projected_snapshot = diagnostics.tool_snapshot().unwrap();
        assert_eq!(
            serde_json::to_value(projected_snapshot).unwrap(),
            serde_json::to_value(original_snapshot).unwrap()
        );
    }

    #[test]
    fn diagnostics_adapter_inspection_failure_does_not_write_and_success_commits_once() {
        let mut harness =
            crate::commands::debug_diagnostics_test_support::DiagnosticsHarness::new();
        harness.app.auto_model = true;
        harness.app.model = "auto".into();
        {
            let mut bundle = harness.app.command_contexts();
            let mut parts = bundle
                .contexts(CommandCapabilities::DEBUG_DIAGNOSTICS)
                .into_parts();
            let diagnostics = parts.debug_diagnostics.as_mut().unwrap();
            assert_eq!(diagnostics.inspect_cache(), Err(codewhale_command_contract::facets::DebugCacheInspectionUnavailable::NoConcreteRoute));
        }
        assert!(harness.app.session.last_cache_inspection.is_none());
        harness.app.auto_model = false;
        harness.app.model = "deepseek-v4-pro".into();
        harness.app.active_route_base_url = "https://example.invalid/v1".into();
        let first = {
            let mut bundle = harness.app.command_contexts();
            let mut parts = bundle
                .contexts(CommandCapabilities::DEBUG_DIAGNOSTICS)
                .into_parts();
            let diagnostics = parts.debug_diagnostics.as_mut().unwrap();
            let observation = diagnostics.inspect_cache().expect("concrete local route");
            assert!(observation.previous.is_none());
            assert!(
                diagnostics.inspect_cache().unwrap().previous.is_none(),
                "observation must not commit itself"
            );
            diagnostics.remember_cache_inspection(observation.current.clone());
            observation.current
        };
        assert_eq!(
            harness
                .app
                .session
                .last_cache_inspection
                .as_ref()
                .unwrap()
                .base_static_prefix_hash,
            first.base_static_prefix_hash
        );
        harness.app.active_route_base_url.clear();
        {
            let mut bundle = harness.app.command_contexts();
            let mut parts = bundle
                .contexts(CommandCapabilities::DEBUG_DIAGNOSTICS)
                .into_parts();
            assert_eq!(
                parts.debug_diagnostics.as_mut().unwrap().inspect_cache(),
                Err(codewhale_command_contract::facets::DebugCacheInspectionUnavailable::MissingCapturedEndpoint),
            );
        }
        assert_eq!(
            harness
                .app
                .session
                .last_cache_inspection
                .as_ref()
                .unwrap()
                .base_static_prefix_hash,
            first.base_static_prefix_hash,
            "failed endpoint lookup must not write"
        );
        harness.app.active_route_base_url = "https://example.invalid/v1".into();
        harness.app.system_prompt = Some(SystemPrompt::Text("changed".into()));
        let mut bundle = harness.app.command_contexts();
        let mut parts = bundle
            .contexts(CommandCapabilities::DEBUG_DIAGNOSTICS)
            .into_parts();
        let observation = parts
            .debug_diagnostics
            .as_mut()
            .unwrap()
            .inspect_cache()
            .unwrap();
        assert_eq!(
            observation.previous.unwrap().base_static_prefix_hash,
            first.base_static_prefix_hash
        );
        assert_ne!(
            observation.current.base_static_prefix_hash,
            first.base_static_prefix_hash
        );
    }

    // -----------------------------------------------------------------------
    // FEAT-018 adapter tests: presentation (D3), media (D4), digest (D5)
    // -----------------------------------------------------------------------

    #[test]
    fn presentation_adapter_resolves_utility_keys_with_english_fallback() {
        let mut app = test_app();
        app.ui_locale = Locale::En;
        let mut bundle = app.command_contexts();
        let mut parts = bundle.parts();
        let presentation = parts.presentation.as_mut().expect("presentation facet");

        // automation_usage has no placeholders.
        let usage = presentation
            .translate("automation_usage", &[])
            .expect("automation usage key");
        assert!(
            usage.contains("/automation"),
            "expected usage text, got {usage}"
        );

        // mcp_recommended_unknown_id needs {recommendations_command}.
        let unknown = presentation
            .translate(
                "mcp_recommended_unknown_id",
                &[("recommendations_command", "/mcp recommendations")],
            )
            .expect("mcp unknown-id key");
        assert!(
            unknown.contains("/mcp recommendations"),
            "expected replacement text, got {unknown}"
        );

        // mcp_recommendation_github needs {endpoint}, {login_command}, {add_command}.
        let github = presentation
            .translate(
                "mcp_recommendation_github",
                &[
                    ("endpoint", "https://api.githubcopilot.com/mcp/"),
                    ("login_command", "/mcp login github"),
                    ("add_command", "/mcp add recommended github"),
                ],
            )
            .expect("github recommendation key");
        assert!(
            github.contains("https://api.githubcopilot.com/mcp/"),
            "{github}"
        );
        assert!(
            !github.contains("{endpoint}"),
            "placeholder must be replaced"
        );
    }

    #[test]
    fn presentation_adapter_rejects_unknown_keys_and_invalid_replacements() {
        let mut app = test_app();
        app.ui_locale = Locale::En;
        let mut bundle = app.command_contexts();
        let mut parts = bundle.parts();
        let presentation = parts.presentation.as_mut().expect("presentation facet");

        let unknown = presentation.translate("no_such_key", &[]);
        assert!(unknown.is_err(), "unknown key must fail safely");
        let err = unknown.unwrap_err();
        assert!(
            !err.contains("no_such_key"),
            "no raw lookup key exposure (D3): {err}"
        );

        // Missing required replacement.
        assert!(
            presentation
                .translate("mcp_recommendation_github", &[])
                .is_err()
        );
        // Extra replacement not present in the template.
        assert!(
            presentation
                .translate("automation_usage", &[("no_such_placeholder", "value")],)
                .is_err()
        );
        // Duplicate replacement names.
        assert!(
            presentation
                .translate(
                    "mcp_recommendation_github",
                    &[
                        ("endpoint", "a"),
                        ("endpoint", "b"),
                        ("login_command", "c"),
                        ("add_command", "d"),
                    ],
                )
                .is_err()
        );
    }

    #[test]
    fn media_adapter_attaches_valid_image_and_preserves_confirm() {
        let tmpdir = tempfile::TempDir::new().expect("tempdir");
        let image_path = tmpdir.path().join("photo.png");
        std::fs::write(&image_path, PNG_1X1).expect("write image fixture");

        let mut app = test_app();
        let mut bundle = app.command_contexts();
        let mut parts = bundle.parts();
        let media = parts.media.as_mut().expect("media facet");
        let receipt = media
            .attach_media(&image_path)
            .expect("valid image attaches");
        assert_eq!(receipt.kind, "image");
        assert_eq!(receipt.path, image_path.canonicalize().expect("canonical"));
        assert!(
            app.input.contains("[Attached image:"),
            "composer must contain the attachment reference"
        );
    }

    #[test]
    fn media_adapter_rejects_invalid_media_atomically() {
        let tmpdir = tempfile::TempDir::new().expect("tempdir");

        // Missing path.
        let mut app = test_app();
        {
            let mut bundle = app.command_contexts();
            let mut parts = bundle.parts();
            let media = parts.media.as_mut().expect("media facet");
            let missing = tmpdir.path().join("missing.png");
            let err = media.attach_media(&missing).unwrap_err();
            assert!(err.contains("Attachment not found"), "{err}");
        }
        assert!(
            app.input.is_empty(),
            "refused attachment must not reach composer"
        );

        // Directory is not a file.
        {
            let mut bundle = app.command_contexts();
            let mut parts = bundle.parts();
            let media = parts.media.as_mut().expect("media facet");
            let dir = tmpdir.path().to_path_buf();
            let err = media.attach_media(&dir).unwrap_err();
            assert!(err.contains("Attachment is not a file"), "{err}");
        }
        assert!(app.input.is_empty());

        // Unsupported extension.
        std::fs::write(tmpdir.path().join("notes.txt"), b"text").expect("write fixture");
        {
            let mut bundle = app.command_contexts();
            let mut parts = bundle.parts();
            let media = parts.media.as_mut().expect("media facet");
            let err = media
                .attach_media(&tmpdir.path().join("notes.txt"))
                .unwrap_err();
            assert!(err.contains("Unsupported attachment type"), "{err}");
        }
        assert!(app.input.is_empty());

        // Corrupt image with a valid extension.
        std::fs::write(tmpdir.path().join("bad.png"), b"not an image").expect("write fixture");
        {
            let mut bundle = app.command_contexts();
            let mut parts = bundle.parts();
            let media = parts.media.as_mut().expect("media facet");
            let err = media
                .attach_media(&tmpdir.path().join("bad.png"))
                .unwrap_err();
            assert!(!err.is_empty(), "corrupt image must fail");
        }
        assert!(app.input.is_empty());
    }

    #[test]
    fn media_adapter_attaches_valid_video_reference() {
        // A real (non-image) media file with a video extension passes the
        // extension gate without byte validation, matching baseline /attach.
        let tmpdir = tempfile::TempDir::new().expect("tempdir");
        let video_path = tmpdir.path().join("clip.mp4");
        std::fs::write(&video_path, b"not a real mp4 but extension-gated").expect("write");

        let mut app = test_app();
        let mut bundle = app.command_contexts();
        let mut parts = bundle.parts();
        let media = parts.media.as_mut().expect("media facet");
        let receipt = media
            .attach_media(&video_path)
            .expect("video path attaches by extension");
        assert_eq!(receipt.kind, "video");
        assert!(app.input.contains("[Attached video:"), "{}", app.input);
    }

    #[test]
    fn workspace_digest_adapter_preserves_no_active_and_failure_semantics() {
        let mut app = test_app();
        app.runtime_services.work = None;
        {
            let mut bundle = app.command_contexts();
            let mut parts = bundle.parts();
            let workspace = parts.workspace.as_mut().expect("workspace facet");
            assert_eq!(
                workspace.operation_digest().expect("no-runtime digest"),
                "No active operations or to-do items."
            );
        }
    }

    #[test]
    fn bundle_construction_performs_no_eager_work() {
        let mut app = test_app();
        let input_before = app.input.clone();
        {
            let mut bundle = app.command_contexts();
            let parts = bundle.parts();
            // Merely constructing the bundle must not mutate composer state or
            // perform capability work; the adapters only run on method calls.
            let _ = parts.media.is_some();
            let _ = parts.presentation.is_some();
            let _ = parts.memory.is_some();
            let _ = parts.project.is_some();
        }
        assert_eq!(app.input, input_before, "no eager composer mutation");
    }
    // FEAT-021 project adapter tests
    // ---------------------------------------------------------------------

    #[test]
    fn key_to_project_message_id_resolves_goal_runtime_keys_and_rejects_unknown() {
        // FEAT-021 D5: only /goal uses runtime translations via the project
        // key map; unknown keys fail safely.
        assert_eq!(
            key_to_project_message_id("goal_control_accepted"),
            Some(MessageId::GoalControlAccepted)
        );
        assert_eq!(
            key_to_project_message_id("goal_status_idle_hint"),
            Some(MessageId::GoalStatusIdleHint)
        );
        assert_eq!(key_to_project_message_id("goal_bogus_key"), None);
        assert_eq!(key_to_project_message_id(""), None);
    }

    #[test]
    fn presentation_translate_resolves_project_keys_with_locale_and_fallback() {
        // The presentation facet resolves the project runtime keys through the
        // current catalog (authoritative English fallback preserved).
        let mut app = test_app();
        let mut bundle = app.command_contexts();
        let mut parts = bundle.parts();
        let presentation = parts.presentation.as_mut().expect("presentation facet");
        let accepted = presentation
            .translate("goal_control_accepted", &[])
            .expect("goal_control_accepted must resolve");
        assert!(
            accepted.contains("Goal control saved"),
            "English fallback text expected: {accepted}"
        );
        let hint = presentation
            .translate("goal_status_idle_hint", &[])
            .expect("goal_status_idle_hint must resolve");
        assert!(hint.contains("not running now"), "hint: {hint}");
        assert!(
            presentation.translate("goal_bogus", &[]).is_err(),
            "unknown key must fail safely"
        );
    }

    // -----------------------------------------------------------------------
    // FEAT-019: memory adapter mappings (D6/D9)
    // -----------------------------------------------------------------------

    /// App with an isolated temp memory file; memory feature enabled or not.
    fn memory_test_app(tmpdir: &TempDir, use_memory: bool) -> App {
        let options = crate::tui::test_support::test_tui_options(tmpdir.path());
        let options = crate::tui::app::TuiOptions {
            memory_path: tmpdir.path().join("memory.md"),
            use_memory,
            ..options
        };
        crate::tui::test_support::test_app_with_options(options)
    }

    /// Give a temp workspace a git origin so workspace identity resolves.
    fn git_origin(workspace: &Path) {
        let init = std::process::Command::new("git")
            .arg("-C")
            .arg(workspace)
            .args(["init", "-q"])
            .status()
            .unwrap();
        assert!(init.success(), "git init must succeed");
        let remote = std::process::Command::new("git")
            .arg("-C")
            .arg(workspace)
            .args(["remote", "add", "origin", "https://example.test/repo.git"])
            .status()
            .unwrap();
        assert!(remote.success(), "git remote add must succeed");
    }

    #[test]
    fn memory_adapter_maps_path_and_enablement() {
        let tmp = TempDir::new().unwrap();
        let mut enabled = memory_test_app(&tmp, true);
        let mut bundle = enabled.command_contexts();
        let memory = bundle.parts().memory.expect("memory facet must be present");
        assert_eq!(memory.memory_path(), tmp.path().join("memory.md"));
        assert!(memory.memory_enabled());

        let mut disabled = memory_test_app(&tmp, false);
        let mut bundle = disabled.command_contexts();
        let memory = bundle.parts().memory.expect("memory facet must be present");
        assert!(!memory.memory_enabled());
    }

    #[test]
    fn memory_adapter_status_and_path_map_native_store() {
        let tmp = TempDir::new().unwrap();
        let mut app = memory_test_app(&tmp, true);
        let mut bundle = app.command_contexts();
        let memory = bundle.parts().memory.expect("memory facet");

        // Fallback root derivation mirrors the legacy handler: a plain
        // `memory.md` file is not a native global source, so the root is the
        // sibling `memory` directory.
        let status = memory.status().expect("status");
        assert_eq!(status.root, tmp.path().join("memory"));
        assert_eq!(
            status.source,
            tmp.path().join("memory").join("global").join("MEMORY.md")
        );
        assert_eq!(
            status.index,
            tmp.path().join("memory").join("store.sqlite3")
        );
        assert_eq!(memory.path().expect("path"), tmp.path().join("memory"));
    }

    #[test]
    fn memory_adapter_workspace_identity_resolves_and_preserves_errors() {
        let tmp = TempDir::new().unwrap();
        git_origin(tmp.path());
        let mut app = memory_test_app(&tmp, true);
        let mut bundle = app.command_contexts();
        let memory = bundle.parts().memory.expect("memory facet");
        // A git origin resolves to a stable workspace identity (sha256 digest).
        let id = memory.workspace_id(tmp.path()).expect("workspace id");
        assert!(!id.is_empty());
        assert_eq!(id, memory.workspace_id(tmp.path()).expect("stable id"));

        // A plain directory without a git origin still gets a stable identity.
        let plain = TempDir::new().unwrap();
        let plain_id = memory.workspace_id(plain.path()).expect("workspace id");
        assert!(!plain_id.is_empty());
        assert_ne!(plain_id, id);
    }

    #[test]
    fn project_adapter_reports_lsp_state_from_the_config() {
        let mut app = test_app();
        app.lsp_config = None;
        let mut bundle = app.command_contexts();
        let project = bundle
            .parts()
            .project
            .expect("project facet must be present");
        assert!(project.lsp_status().contains("no `[lsp]` table"));
        assert!(project.lsp_approve(&["rust"]).is_err());
    }

    #[test]
    fn project_adapter_approves_and_revokes_servers_for_the_trusted_workspace() {
        let folder = tempfile::tempdir().unwrap();
        let mut app = test_app();
        app.workspace = folder.path().to_path_buf();
        app.lsp_config = Some(codewhale_lsp::LspConfig::default());
        let mut bundle = app.command_contexts();
        let project = bundle
            .parts()
            .project
            .expect("project facet must be present");

        assert!(project.lsp_approve(&["rust"]).is_err(), "needs saved trust");
        codewhale_runtime::test_support::trust_workspace(folder.path());
        assert!(project.lsp_approve(&["nonsense"]).is_err());
        assert!(project.lsp_approve(&[]).unwrap().contains("rust-analyzer"));
        project.lsp_approve(&["rust"]).unwrap();
        let status = project.lsp_status();
        let rust_line = status
            .lines()
            .find(|line| line.trim_start().starts_with("rust "))
            .unwrap();
        assert!(rust_line.contains("approved") && !rust_line.contains("not approved"));
        assert!(status.contains("/lsp approve go"));
        assert!(project.lsp_revoke(&["rust"]).unwrap().contains("Revoked"));
        assert!(project.lsp_status().contains("/lsp approve rust"));
        assert!(project.lsp_revoke(&[]).is_err());
    }

    #[test]
    fn project_adapter_goal_projection_preserves_visible_and_effective_state() {
        let mut app = test_app();
        app.goal.objective = Some("Ship FEAT-021".to_string());
        app.goal.status = codewhale_engine::tools::goal::GoalStatus::Active;
        app.goal.time_used_seconds = 42;
        app.goal.token_budget = Some(50_000);
        app.goal.tokens_used = 1_000;
        app.goal.continuation_count = 3;
        app.session.total_conversation_tokens = 2_000;
        app.goal_continuation_waiting = true;
        app.is_loading = false;
        app.api_messages_mut().push(codewhale_models::Message {
            role: codewhale_models::Role::User,
            content: vec![codewhale_models::ContentBlock::Text {
                text: "work".to_string(),
                cache_control: None,
            }],
        });

        let mut bundle = app.command_contexts();
        let project = bundle
            .parts()
            .project
            .expect("project facet must be present");
        let goal = project.goal_state();
        assert_eq!(goal.objective.as_deref(), Some("Ship FEAT-021"));
        assert_eq!(goal.status, ProjectGoalStatus::Active);
        assert_eq!(goal.time_used_seconds, 42);
        assert_eq!(goal.token_budget, Some(50_000));
        assert_eq!(goal.tokens_used, 1_000);
        assert_eq!(goal.session_total_tokens, 2_000);
        assert_eq!(goal.continuation_count, 3);
        assert!(!goal.pending_controls);
        assert!(goal.goal_continuation_waiting);
        assert!(goal.conversation_present);

        // Pending controls flip the effective source to the durable state.
        app.pending_goal_controls
            .push_back(crate::tui::app::PendingGoalControl {
                goal_id: None,
                intent: crate::tui::app::GoalControlIntent::SetStatus {
                    status: codewhale_engine::tools::goal::GoalStatus::Paused,
                    clear: false,
                },
                dispatched: false,
            });
        app.last_known_goal_state = Some(codewhale_engine::session_manager::SessionGoalState {
            schema_version: 1,
            goal_id: None,
            last_gap_fingerprint: None,
            repeated_gap_count: 0,
            last_gap_pass: None,
            objective: "Durable objective".to_string(),
            status: codewhale_engine::session_manager::SessionGoalStatus::Paused,
            token_budget: None,
            tokens_used: 0,
            time_used_seconds: 0,
            continuation_count: 0,
            elapsed_seconds: 0,
            pause_reason: None,
        });
        let mut bundle = app.command_contexts();
        let project = bundle
            .parts()
            .project
            .expect("project facet must be present");
        let goal = project.goal_state();
        assert!(goal.pending_controls);
        assert_eq!(
            goal.last_known_objective.as_deref(),
            Some("Durable objective")
        );
        assert_eq!(goal.last_known_status, Some(ProjectGoalStatus::Paused));
    }

    #[test]
    fn project_adapter_exposure_matches_main_envelope_model() {
        // main's envelope always populates every adapter (no capability
        // bitmask yet); the project facet is present and usable, and the
        // handlers destructure only the facets they need.
        let mut app = test_app();
        let mut bundle = app.command_contexts();
        let parts = bundle.parts();
        assert!(parts.project.is_some());
        assert!(parts.workspace.is_some());
        assert!(parts.presentation.is_some());
    }

    #[test]
    fn memory_adapter_search_remember_get_export_reindex_work() {
        let tmp = TempDir::new().unwrap();
        let mut app = memory_test_app(&tmp, true);
        let mut bundle = app.command_contexts();
        let memory = bundle.parts().memory.expect("memory facet");

        // Global remember produces a portable remembered location.
        let remembered = memory
            .remember(MemoryRememberTarget::Global, "alpha note")
            .expect("remember global");
        assert!(remembered.source.ends_with("global/MEMORY.md"));
        // Structured records have no line position; the anchor is the scope's
        // compatibility MEMORY.md path, not a byte offset into it.
        assert_eq!(remembered.line_start, 0);

        // Workspace remember targets the workspace scope with the typed id.
        git_origin(tmp.path());
        let workspace_id = memory.workspace_id(tmp.path()).expect("id");
        let workspace_note = memory
            .remember(
                MemoryRememberTarget::Workspace { workspace_id },
                "workspace-only note",
            )
            .expect("remember workspace");
        assert!(
            workspace_note
                .source
                .to_string_lossy()
                .contains("workspace")
        );

        // Search finds workspace-scoped content only for the given workspace.
        let hits = memory
            .search(tmp.path(), "workspace-only", 10)
            .expect("search");
        assert_eq!(hits.len(), 1);
        assert!(hits[0].text.contains("workspace-only note"));
        assert_eq!(hits[0].line_start, 0);
        // Empty results stay a typed empty vec, never an error.
        assert!(
            memory
                .search(tmp.path(), "zzz-no-match", 10)
                .expect("empty search")
                .is_empty()
        );

        // Get distinguishes found from not-found (first rowid is 1).
        match memory.get(tmp.path(), 1) {
            Ok(MemoryGetOutcome::Found(hit)) => assert!(!hit.text.is_empty()),
            other => panic!("expected found entry, got {other:?}"),
        }
        assert_eq!(
            memory.get(tmp.path(), 999_999).expect("get"),
            MemoryGetOutcome::NotFound
        );

        // Export carries the document; reindex reports the typed count.
        let exported = memory.export().expect("export");
        assert!(exported.content.contains("alpha note"));
        assert!(exported.content.contains("workspace-only note"));
        assert!(memory.reindex().expect("reindex").entry_count >= 1);
    }

    #[test]
    fn memory_adapter_import_distinguishes_imported_from_skipped() {
        let tmp = TempDir::new().unwrap();
        let legacy = tmp.path().join("memory.md");
        std::fs::write(&legacy, "# legacy\n\n- imported line").unwrap();
        let mut app = memory_test_app(&tmp, true);
        let mut bundle = app.command_contexts();
        let memory = bundle.parts().memory.expect("memory facet");

        let imported = memory.import().expect("import");
        let MemoryImportOutcome::Imported { destination } = imported else {
            panic!("first import must be imported");
        };
        assert!(destination.ends_with("global/MEMORY.md"));

        // Idempotent: an existing global source reports skipped.
        assert_eq!(
            memory.import().expect("second"),
            MemoryImportOutcome::Skipped
        );
    }

    #[test]
    fn memory_adapter_deletes_are_scoped_and_preserve_other_memory() {
        let tmp = TempDir::new().unwrap();
        git_origin(tmp.path());
        let mut app = memory_test_app(&tmp, true);
        let mut bundle = app.command_contexts();
        let memory = bundle.parts().memory.expect("memory facet");

        memory
            .remember(MemoryRememberTarget::Global, "keep global")
            .expect("global");
        let workspace_id = memory.workspace_id(tmp.path()).expect("id");
        memory
            .remember(
                MemoryRememberTarget::Workspace { workspace_id },
                "remove workspace",
            )
            .expect("workspace");

        // Workspace deletion removes only the workspace scope.
        memory
            .delete_workspace(tmp.path())
            .expect("workspace delete");
        assert!(
            memory
                .search(tmp.path(), "remove workspace", 10)
                .expect("search")
                .is_empty()
        );
        assert_eq!(
            memory.search(tmp.path(), "keep global", 10).unwrap().len(),
            1
        );

        // Global deletion removes the global scope but keeps the workspace one.
        memory
            .remember(
                MemoryRememberTarget::Workspace {
                    workspace_id: memory.workspace_id(tmp.path()).expect("id"),
                },
                "workspace survivor",
            )
            .expect("workspace again");
        memory
            .delete(MemoryDeleteScope::Global)
            .expect("global delete");
        assert!(
            memory
                .search(tmp.path(), "keep global", 10)
                .expect("search")
                .is_empty()
        );
        assert_eq!(
            memory
                .search(tmp.path(), "workspace survivor", 10)
                .unwrap()
                .len(),
            1
        );

        // All deletion removes every scope.
        memory.delete(MemoryDeleteScope::All).expect("all delete");
        assert!(
            memory
                .search(tmp.path(), "workspace survivor", 10)
                .expect("search")
                .is_empty()
        );
    }

    #[test]
    fn memory_adapter_deletes_workspace_without_an_origin() {
        let tmp = TempDir::new().unwrap();
        let mut app = memory_test_app(&tmp, true);
        let mut bundle = app.command_contexts();
        let memory = bundle.parts().memory.expect("memory facet");
        memory
            .delete_workspace(tmp.path())
            .expect("plain folder still has a workspace id");
    }

    #[test]
    fn envelope_exposes_only_declared_capabilities() {
        let tmp = TempDir::new().unwrap();
        let mut app = memory_test_app(&tmp, true);
        let mut bundle = app.command_contexts();

        // Memory-only: memory present, workspace/session absent.
        let parts = bundle.contexts(CommandCapabilities::MEMORY).into_parts();
        assert!(parts.memory.is_some());
        assert!(parts.workspace.is_none());
        assert!(parts.session.is_none());

        // Workspace-only: memory absent.
        let parts = bundle.contexts(CommandCapabilities::WORKSPACE).into_parts();
        assert!(parts.workspace.is_some());
        assert!(parts.memory.is_none());

        // Workspace | MEMORY: both present, presentation/media absent.
        let parts = bundle
            .contexts(CommandCapabilities::WORKSPACE.union(CommandCapabilities::MEMORY))
            .into_parts();
        assert!(parts.workspace.is_some());
        assert!(parts.memory.is_some());
        assert!(parts.presentation.is_none());
        assert!(parts.media.is_none());

        // Lifecycle-only: lifecycle present and every unrelated slot absent.
        let parts = bundle
            .contexts(CommandCapabilities::SESSION_LIFECYCLE)
            .into_parts();
        assert!(parts.lifecycle.is_some());
        assert!(parts.session.is_none());
        assert!(parts.model.is_none());
        assert!(parts.cost.is_none());
        assert!(parts.mode_policy.is_none());
        assert!(parts.system_prompt.is_none());
        assert!(parts.skills.is_none());
        assert!(parts.workspace.is_none());
        assert!(parts.presentation.is_none());
        assert!(parts.media.is_none());
        assert!(parts.memory.is_none());
        assert!(parts.project.is_none());
        assert!(parts.skill_group.is_none());
        assert!(parts.plugin.is_none());

        // Control-only: control present and every unrelated slot absent.
        let parts = bundle
            .contexts(CommandCapabilities::SESSION_CONTROL)
            .into_parts();
        assert!(parts.control.is_some());
        assert!(parts.session.is_none());
        assert!(parts.model.is_none());
        assert!(parts.cost.is_none());
        assert!(parts.mode_policy.is_none());
        assert!(parts.system_prompt.is_none());
        assert!(parts.skills.is_none());
        assert!(parts.workspace.is_none());
        assert!(parts.presentation.is_none());
        assert!(parts.media.is_none());
        assert!(parts.memory.is_none());
        assert!(parts.project.is_none());
        assert!(parts.skill_group.is_none());
        assert!(parts.plugin.is_none());
        assert!(parts.lifecycle.is_none());

        // `/remote-env`: exactly control plus presentation.
        let parts = bundle
            .contexts(CommandCapabilities::SESSION_CONTROL.union(CommandCapabilities::PRESENTATION))
            .into_parts();
        assert!(parts.control.is_some());
        assert!(parts.presentation.is_some());
        assert!(parts.session.is_none());
        assert!(parts.workspace.is_none());
        assert!(parts.lifecycle.is_none());
        assert!(parts.plugin.is_none());

        // Unrelated capability: memory, lifecycle, and control all absent.
        let parts = bundle.contexts(CommandCapabilities::SESSION).into_parts();
        assert!(parts.session.is_some());
        assert!(parts.memory.is_none());
        assert!(parts.lifecycle.is_none());
        assert!(parts.control.is_none());
    }

    // ─── FEAT-022 skill-group adapter tests ───────────────────────────────────

    /// Seals the user's home for the duration of the test under the
    /// crate-wide env mutex (keeps global skill/snapshot discovery hermetic).
    fn scoped_home(_workspace: &TempDir) -> crate::test_support::SealedHome {
        crate::test_support::SealedHome::new()
    }

    /// The fixture's skills dir lives inside its workspace, so the workspace
    /// must be trusted for those skills to load.
    fn skill_test_app(tmp: &TempDir, skills_dir: &Path) -> App {
        crate::test_support::trust_workspace(tmp.path());
        let mut options = crate::tui::test_support::test_tui_options(tmp.path());
        options.skills_dir = skills_dir.to_path_buf();
        crate::tui::test_support::test_app_with_options(options)
    }

    fn write_skill(dir: &Path, name: &str) {
        let skill_dir = dir.join(name);
        std::fs::create_dir_all(&skill_dir).unwrap();
        std::fs::write(
            skill_dir.join("SKILL.md"),
            format!("---\nname: {name}\ndescription: {name} skill\n---\n{name} instructions"),
        )
        .unwrap();
    }

    #[test]
    fn skill_group_projection_maps_native_skills_and_dirs() {
        let tmp = TempDir::new().unwrap();
        let _home = scoped_home(&tmp);
        crate::test_support::trust_workspace(tmp.path());
        let skills_dir = tmp.path().join("skills");
        write_skill(&skills_dir, "demo");
        let mut app = skill_test_app(&tmp, &skills_dir);
        let mut bundle = app.command_contexts();
        let group = bundle
            .parts()
            .skill_group
            .expect("skill_group facet must be present");
        let projection = group.skill_registry_projection();
        assert_eq!(projection.total, 1);
        assert_eq!(projection.entries.len(), 1);
        assert_eq!(projection.entries[0].name, "demo");
        assert_eq!(projection.entries[0].description, "demo skill");
        assert_eq!(projection.entries[0].source, SkillSourceKind::Native);
        assert!(projection.entries[0].path.is_some());
        assert_eq!(projection.skills_dir, skills_dir.display().to_string());
        assert!(!projection.dirs.is_empty());
        assert!(projection.warnings.is_empty());
    }

    #[test]
    fn skill_group_projection_reports_empty_registry() {
        let tmp = TempDir::new().unwrap();
        let _home = scoped_home(&tmp);
        let skills_dir = tmp.path().join("skills");
        std::fs::create_dir_all(&skills_dir).unwrap();
        let mut app = skill_test_app(&tmp, &skills_dir);
        let mut bundle = app.command_contexts();
        let group = bundle
            .parts()
            .skill_group
            .expect("skill_group facet must be present");
        let projection = group.skill_registry_projection();
        assert_eq!(projection.total, 0);
        assert!(projection.entries.is_empty());
    }

    #[test]
    fn skill_group_activation_sets_active_skill_and_history() {
        let tmp = TempDir::new().unwrap();
        let _home = scoped_home(&tmp);
        let skills_dir = tmp.path().join("skills");
        write_skill(&skills_dir, "demo");
        let mut app = skill_test_app(&tmp, &skills_dir);
        {
            let mut bundle = app.command_contexts();
            let group = bundle
                .parts()
                .skill_group
                .expect("skill_group facet must be present");
            let outcome = group.activate_skill("demo").unwrap();
            assert_eq!(outcome.name, "demo");
            assert_eq!(outcome.description, "demo skill");
        }
        assert!(app.active_skill.is_some());
        assert!(
            app.active_skill
                .as_deref()
                .unwrap()
                .contains("# Skill: demo")
        );
        assert!(app.active_skill_provenance.is_none());
        assert!(!app.history.is_empty());
    }

    #[test]
    fn skill_group_activation_looks_up_exact_name() {
        // The `/skill new` -> skill-creator alias is handler-side parsing
        // (Phase 4); the delegate performs an exact host lookup.
        let tmp = TempDir::new().unwrap();
        let _home = scoped_home(&tmp);
        let skills_dir = tmp.path().join("skills");
        write_skill(&skills_dir, "skill-creator");
        let mut app = skill_test_app(&tmp, &skills_dir);
        {
            let mut bundle = app.command_contexts();
            let group = bundle
                .parts()
                .skill_group
                .expect("skill_group facet must be present");
            let outcome = group.activate_skill("skill-creator").unwrap();
            assert_eq!(outcome.name, "skill-creator");
        }
        assert!(app.active_skill.is_some());
    }

    #[test]
    fn skill_group_activation_not_found_lists_available() {
        let tmp = TempDir::new().unwrap();
        let _home = scoped_home(&tmp);
        let skills_dir = tmp.path().join("skills");
        write_skill(&skills_dir, "demo");
        let mut app = skill_test_app(&tmp, &skills_dir);
        {
            let mut bundle = app.command_contexts();
            let group = bundle
                .parts()
                .skill_group
                .expect("skill_group facet must be present");
            let err = group.activate_skill("missing").unwrap_err();
            match err {
                SkillActivationError::NotFound {
                    requested,
                    available,
                    ..
                } => {
                    assert_eq!(requested, "missing");
                    assert!(available.contains(&"demo".to_string()));
                }
                _ => panic!("expected NotFound"),
            }
        }
        assert!(app.active_skill.is_none());
    }

    #[test]
    fn skill_group_install_invalid_source_returns_safe_error() {
        let tmp = TempDir::new().unwrap();
        let _home = scoped_home(&tmp);
        let skills_dir = tmp.path().join("skills");
        std::fs::create_dir_all(&skills_dir).unwrap();
        let mut app = skill_test_app(&tmp, &skills_dir);
        {
            let mut bundle = app.command_contexts();
            let group = bundle
                .parts()
                .skill_group
                .expect("skill_group facet must be present");
            let err = group.install_skill(None, "   ").unwrap_err();
            assert!(err.contains("Invalid install source"), "{err}");
        }
    }

    #[test]
    fn skill_group_review_ready_sets_side_effects() {
        let tmp = TempDir::new().unwrap();
        let _home = scoped_home(&tmp);
        let skills_dir = tmp.path().join("skills");
        write_skill(&skills_dir, "review");
        let mut app = skill_test_app(&tmp, &skills_dir);
        {
            let mut bundle = app.command_contexts();
            let group = bundle
                .parts()
                .skill_group
                .expect("skill_group facet must be present");
            let outcome = group.run_review().unwrap();
            assert_eq!(outcome, ReviewOutcome::Ready);
        }
        assert!(app.active_skill.is_some());
        assert!(app.active_skill_provenance.is_none());
        assert!(!app.history.is_empty());
    }

    #[test]
    fn skill_group_review_not_found_reports_searched_dirs() {
        let tmp = TempDir::new().unwrap();
        let _home = scoped_home(&tmp);
        let skills_dir = tmp.path().join("skills");
        std::fs::create_dir_all(&skills_dir).unwrap();
        let mut app = skill_test_app(&tmp, &skills_dir);
        {
            let mut bundle = app.command_contexts();
            let group = bundle
                .parts()
                .skill_group
                .expect("skill_group facet must be present");
            let outcome = group.run_review().unwrap();
            match outcome {
                ReviewOutcome::NotFound {
                    skills_dir: found_dir,
                    global_dir,
                    warnings,
                } => {
                    assert_eq!(found_dir, skills_dir.display().to_string());
                    assert_eq!(
                        global_dir,
                        codewhale_skills::default_skills_dir().display().to_string()
                    );
                    assert!(warnings.is_empty());
                }
                _ => panic!("expected NotFound"),
            }
        }
        assert!(app.active_skill.is_none());
    }

    #[test]
    fn skill_group_snapshot_list_and_restore_roundtrip() {
        for in_runtime in [false, true] {
            let tmp = TempDir::new().unwrap();
            let _home = scoped_home(&tmp);
            let skills_dir = tmp.path().join("skills");
            let file = tmp.path().join("a.txt");
            let repo = codewhale_snapshot::SnapshotRepo::open_or_init(tmp.path()).unwrap();
            std::fs::write(&file, b"v1").unwrap();
            repo.snapshot("pre-turn:1").unwrap();
            std::fs::write(&file, b"v2").unwrap();
            let mut app = skill_test_app(&tmp, &skills_dir);
            {
                let mut bundle = app.command_contexts();
                let group = bundle
                    .parts()
                    .skill_group
                    .expect("skill_group facet must be present");
                let entries = group.snapshot_list(20).unwrap();
                assert_eq!(entries.len(), 1);
                assert_eq!(entries[0].label, "pre-turn:1");
                assert!(!entries[0].id.is_empty());
                let mut restore = || {
                    group.restore_snapshot(&entries[0].id).unwrap();
                    assert!(
                        group
                            .restore_snapshot("not-a-snapshot")
                            .unwrap_err()
                            .starts_with("Restore failed:")
                    );
                };
                if in_runtime {
                    tokio::runtime::Builder::new_multi_thread()
                        .worker_threads(1)
                        .enable_all()
                        .build()
                        .unwrap()
                        .block_on(async { restore() });
                } else {
                    restore();
                }
            }
            assert_eq!(std::fs::read_to_string(&file).unwrap(), "v1");
        }
    }

    #[test]
    fn skill_group_approval_state_reflects_app_posture() {
        let tmp = TempDir::new().unwrap();
        let _home = scoped_home(&tmp);
        let skills_dir = tmp.path().join("skills");
        let mut app = skill_test_app(&tmp, &skills_dir);
        app.yolo = true;
        app.trust_mode = false;
        {
            let mut bundle = app.command_contexts();
            let group = bundle
                .parts()
                .skill_group
                .expect("skill_group facet must be present");
            let state = group.approval_state();
            assert!(state.yolo);
            assert!(!state.trust_mode);
        }
        app.yolo = false;
        app.trust_mode = true;
        {
            let mut bundle = app.command_contexts();
            let group = bundle
                .parts()
                .skill_group
                .expect("skill_group facet must be present");
            let state = group.approval_state();
            assert!(!state.yolo);
            assert!(state.trust_mode);
        }
    }

    #[test]
    fn portable_scope_maps_both_scopes_and_none() {
        use codewhale_skills::mutation::SkillTargetScope as TuiScope;
        assert_eq!(
            portable_scope(Some(SkillTargetScope::Project)),
            Some(TuiScope::Project)
        );
        assert_eq!(
            portable_scope(Some(SkillTargetScope::Global)),
            Some(TuiScope::Global)
        );
        assert_eq!(portable_scope(None), None);
    }

    #[test]
    fn portable_mutation_receipt_maps_distinct_outcomes() {
        use codewhale_skills::audit::SkillActionKind;
        use codewhale_skills::mutation::{
            SkillMutationOutcome as TuiOutcome, SkillMutationReceipt as TuiReceipt,
        };
        use codewhale_skills::roots::SkillScope;
        let make = |outcome: TuiOutcome| TuiReceipt {
            action: SkillActionKind::Install,
            name: "demo".to_string(),
            scope: SkillScope::Global,
            safe_target_path: "/tmp/demo".to_string(),
            outcome,
        };
        let installed = portable_mutation_receipt(&make(TuiOutcome::Installed));
        assert_eq!(installed.outcome, SkillMutationOutcome::Installed);
        assert_eq!(installed.name, "demo");
        assert_eq!(installed.safe_target_path, "/tmp/demo");

        let approval =
            portable_mutation_receipt(&make(TuiOutcome::NeedsApproval("acme.com".to_string())));
        assert_eq!(
            approval.outcome,
            SkillMutationOutcome::NeedsApproval("acme.com".to_string())
        );

        let denied =
            portable_mutation_receipt(&make(TuiOutcome::NetworkDenied("acme.com".to_string())));
        assert_eq!(
            denied.outcome,
            SkillMutationOutcome::NetworkDenied("acme.com".to_string())
        );
        assert_ne!(installed.outcome, denied.outcome);
    }

    #[test]
    fn skill_group_adapter_exposure_matches_main_envelope_model() {
        // The envelope populates the skill_group slot alongside the other
        // adapters; handlers destructure only their declared facets (D4).
        let mut app = test_app();
        let mut bundle = app.command_contexts();
        let parts = bundle.parts();
        assert!(parts.skill_group.is_some());
        assert!(parts.project.is_some());
        assert!(parts.skills.is_some());
    }

    // ------------------------------------------------------------------
    // FEAT-020 plugin adapter tests
    // ------------------------------------------------------------------

    fn plugin_test_app(tmpdir: &TempDir) -> App {
        let options = crate::tui::test_support::test_tui_options(tmpdir.path());
        let mut app = crate::tui::test_support::test_app_with_options(options);
        app.ui_locale = Locale::En;
        app
    }

    /// Write a minimal plugin bundle into the temp workspace's
    /// `.codewhale/plugins` so the adapter can read real host data.
    fn write_demo_bundle(root: &Path) {
        let bundle = root.join(".codewhale/plugins/demo");
        std::fs::create_dir_all(bundle.join("skills/hello")).unwrap();
        std::fs::write(
            bundle.join("plugin.toml"),
            "schema_version = 1\n[plugin]\nname = \"demo\"\nversion = \"1.0.0\"\ndescription = \"Import spreadsheet data safely\"\n[skills]\npath = \"skills\"\n",
        )
        .unwrap();
        std::fs::write(
            bundle.join("skills/hello/SKILL.md"),
            "---\nname: hello\ndescription: hello\n---\nbody\n",
        )
        .unwrap();
    }

    #[test]
    fn plugin_adapter_summaries_and_detail_project_host_data() {
        let tmp = TempDir::new().unwrap();
        write_demo_bundle(tmp.path());
        let mut app = plugin_test_app(&tmp);
        // Discover only the demo bundle: the host's real `~/.codewhale/plugins`
        // and materialized builtin plugins must not leak diagnostics into this
        // assertion (they did on a shared CI agent).
        let plugin_config = codewhale_plugins::discovery::DiscoveryConfig {
            workspace: tmp.path().to_path_buf(),
            user_plugins_dir: tmp.path().join("user-plugins"),
            workspace_plugins_dir: tmp.path().join(".codewhale/plugins"),
            builtin_plugin_dirs: Vec::new(),
            state_path: tmp.path().join("user-plugins/state.json"),
        };
        let discovery = codewhale_plugins::PluginDiscoveryContext::from_config_and_environment(
            &plugin_config,
            codewhale_plugins::HostEnvironment::capture(),
        );
        app.plugin_registry = discovery.registry_for_workspace(tmp.path());
        let mut bundle = app.command_contexts();
        let mut parts = bundle
            .contexts(
                CommandCapabilities::WORKSPACE
                    .union(CommandCapabilities::PRESENTATION)
                    .union(CommandCapabilities::PLUGIN),
            )
            .into_parts();
        let plugin = parts.plugin.as_deref_mut().unwrap();

        let summaries = plugin.summaries().unwrap();
        assert!(!summaries.is_empty());
        let summary = summaries
            .iter()
            .find(|s| s.name == "demo")
            .expect("demo summary");
        assert_eq!(summary.compatibility, "full");
        assert!(
            summary.inventory.starts_with("skills=1"),
            "inventory summary: {}",
            summary.inventory
        );

        let detail = plugin.detail("demo").unwrap();
        assert_eq!(detail.name, "demo");
        assert_eq!(detail.version, "1.0.0");
        assert_eq!(detail.skills, vec!["demo:hello"]);
        assert_eq!(detail.trust_status, "not-reviewed");

        // Unknown selector fails safely.
        assert!(plugin.detail("nope").is_err());
        // Registry diagnostics empty for a clean bundle.
        assert!(plugin.registry_diagnostics().is_empty());
        assert!(plugin.validation_is_clean());
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn plugin_adapter_dsh_preview_runs_from_live_runtime() {
        let _home = crate::test_support::SealedHome::new();
        if codewhale_engine::extension_host::test_support::node_for_tests(
            "plugin_adapter_dsh_preview_runs_from_live_runtime",
        )
        .is_none()
        {
            return;
        }
        let tmp = TempDir::new().unwrap();
        let mut app = plugin_test_app(&tmp);
        let before = app.plugin_registry.len();
        let package = codewhale_engine::extension_host::test_support::fixtures_dir()
            .join("raw-agent-presets/source");
        let mut bundle = app.command_contexts();
        let mut parts = bundle.contexts(CommandCapabilities::PLUGIN).into_parts();
        let plugin = parts.plugin.as_deref_mut().unwrap();
        let review = plugin
            .dsh_preview(&package)
            .expect("live TUI Native review");
        assert_eq!(review.plugin_name, "raw-agent-presets");
        assert_eq!(
            review.source_package.as_deref(),
            Some("@demo/raw-agent-presets")
        );
        assert_eq!(review.content_hash.len(), 64);
        assert!(review.manual_ports.is_empty(), "{:?}", review.manual_ports);
        assert_eq!(plugin.len(), before, "preview must not install a bundle");
    }

    #[test]
    fn plugin_adapter_registry_mutations_and_suggest_are_behavior_faithful() {
        let tmp = TempDir::new().unwrap();
        write_demo_bundle(tmp.path());
        let mut app = plugin_test_app(&tmp);
        // Discover only the demo bundle: the host's real `~/.codewhale/plugins`
        // and materialized builtin plugins must not leak diagnostics into this
        // assertion (they did on a shared CI agent).
        let plugin_config = codewhale_plugins::discovery::DiscoveryConfig {
            workspace: tmp.path().to_path_buf(),
            user_plugins_dir: tmp.path().join("user-plugins"),
            workspace_plugins_dir: tmp.path().join(".codewhale/plugins"),
            builtin_plugin_dirs: Vec::new(),
            state_path: tmp.path().join("user-plugins/state.json"),
        };
        let discovery = codewhale_plugins::PluginDiscoveryContext::from_config_and_environment(
            &plugin_config,
            codewhale_plugins::HostEnvironment::capture(),
        );
        app.plugin_registry = discovery.registry_for_workspace(tmp.path());
        // Capture the review token before borrowing the mutable facet.
        let demo = app.plugin_registry.get("demo").unwrap();
        let token = format!("{}.{}", demo.content_hash, demo.capability_hash);

        let mut bundle = app.command_contexts();
        let mut parts = bundle.contexts(CommandCapabilities::PLUGIN).into_parts();
        let plugin = parts.plugin.as_deref_mut().unwrap();

        // Read-only suggest does not mutate anything.
        let before = plugin.len();
        let _ = plugin.suggest("spreadsheet");
        assert_eq!(plugin.len(), before);
        assert_eq!(plugin.summaries().unwrap().len(), before);

        // enable on an untrusted bundle routes to review (safe error), not a mutation.
        let err = plugin.enable("demo").unwrap_err();
        assert!(err.contains("requires review"));

        // trust with a wrong token fails safely.
        assert!(plugin.trust("demo", "bogus.token").is_err());

        // trust with the exact token succeeds.
        plugin.trust("demo", &token).unwrap();
        assert!(plugin.detail("demo").unwrap().trusted);

        // enable now succeeds.
        plugin.enable("demo").unwrap();
        assert!(plugin.detail("demo").unwrap().enabled);

        // disable clears active skill and marks disabled.
        plugin.disable("demo").unwrap();
        assert!(!plugin.detail("demo").unwrap().enabled);

        // revoke_trust flips trust back off.
        plugin.revoke_trust("demo").unwrap();
        assert!(!plugin.detail("demo").unwrap().trusted);
    }

    #[test]
    fn plugin_adapter_exposure_is_exactly_declared_capabilities() {
        let tmp = TempDir::new().unwrap();
        let mut app = plugin_test_app(&tmp);
        let mut bundle = app.command_contexts();

        // Plugin-only: plugin present, everything else absent.
        let parts = bundle.contexts(CommandCapabilities::PLUGIN).into_parts();
        assert!(parts.plugin.is_some());
        assert!(parts.workspace.is_none());
        assert!(parts.presentation.is_none());
        assert!(parts.memory.is_none());

        // Workspace | PRESENTATION | PLUGIN: all three present, media/memory absent.
        let parts = bundle
            .contexts(
                CommandCapabilities::WORKSPACE
                    .union(CommandCapabilities::PRESENTATION)
                    .union(CommandCapabilities::PLUGIN),
            )
            .into_parts();
        assert!(parts.plugin.is_some());
        assert!(parts.workspace.is_some());
        assert!(parts.presentation.is_some());
        assert!(parts.media.is_none());
        assert!(parts.memory.is_none());

        // Undeclared capability: plugin absent.
        let parts = bundle.contexts(CommandCapabilities::SESSION).into_parts();
        assert!(parts.session.is_some());
        assert!(parts.plugin.is_none());
    }

    // ---------------------------------------------------------------------------
    // FEAT-023 Phase 3: SessionLifecycleAdapter tests (Tasks 3.2/3.4).
    // Every delegate is exercised over the real App with an isolated CODEWHALE_HOME
    // so SessionManager writes stay inside the temp directory. The bundle borrows
    // `App` for its whole life, so each test scopes the facet and re-reads `App`
    // only after dropping it (adapters borrow through the host `RefCell` at call
    // time, but the bundle itself holds the `&mut App`).
    // ---------------------------------------------------------------------------

    fn lifecycle_test_app(tmpdir: &TempDir) -> App {
        let options = crate::tui::test_support::test_tui_options(tmpdir.path());
        App::new(options, &codewhale_runtime::config::Config::default())
    }

    /// Point CODEWHALE_HOME at `tmp/home` with a pre-created sessions directory so
    /// `SessionManager::default_location()` resolves inside the temp sandbox.
    fn lifecycle_home_guard(tmpdir: &TempDir) -> crate::test_support::EnvVarGuard {
        let home = tmpdir.path().join("home");
        let sessions = home.join("sessions");
        std::fs::create_dir_all(&sessions).expect("create sandbox sessions dir");
        crate::test_support::EnvVarGuard::set("CODEWHALE_HOME", &home)
    }

    fn user_message(text: &str) -> Message {
        Message {
            role: codewhale_models::Role::User,
            content: vec![codewhale_models::ContentBlock::Text {
                text: text.to_string(),
                cache_control: None,
            }],
        }
    }

    #[test]
    fn lifecycle_dispatch_transition_blocking_wins_over_io() {
        let tmpdir = TempDir::new().unwrap();
        let _lock = crate::test_support::lock_test_env();
        let mut app = lifecycle_test_app(&tmpdir);
        app.is_loading = true;
        app.current_session_id = Some("active-session".to_string());
        app.api_messages_mut().push(user_message("in flight"));

        for (command, expected) in [
            ("/fork", "Cannot fork a session"),
            ("/fork other-session", "Cannot fork a session"),
            ("/load does-not-exist.json", "Cannot load a session"),
            ("/new", "Cannot start a new session"),
            ("/branch entry-1", "Cannot branch"),
        ] {
            let result = crate::commands::execute(command, &mut app);
            assert!(result.is_error, "{command}: {result:?}");
            assert!(result.action.is_none(), "{command}: {result:?}");
            assert!(
                result
                    .message
                    .as_deref()
                    .is_some_and(|text| text.contains(expected)),
                "{command}: {result:?}"
            );
            assert_eq!(app.current_session_id.as_deref(), Some("active-session"));
            assert_eq!(app.api_messages.len(), 1);
        }
    }

    #[test]
    fn lifecycle_adapter_save_and_fork_roundtrip_preserves_history() {
        let tmpdir = TempDir::new().unwrap();
        let _lock = crate::test_support::lock_test_env();
        let _home = lifecycle_home_guard(&tmpdir);
        let mut app = lifecycle_test_app(&tmpdir);
        app.api_messages_mut()
            .push(user_message("try another path"));

        let save_path = tmpdir.path().join("parent.json");
        {
            let mut bundle = app.command_contexts();
            let mut parts = bundle.parts();
            let facet = parts.lifecycle.as_deref_mut().expect("lifecycle slot");
            let saved = facet
                .save_session(Some(save_path.display().to_string()))
                .expect("save ok");
            assert!(save_path.exists());
            assert!(!saved.display_path.is_empty());
            assert!(!saved.truncated_id.is_empty());
        }
        let parent_id = app
            .current_session_id
            .clone()
            .expect("save sets session id");
        {
            let mut bundle = app.command_contexts();
            let mut parts = bundle.parts();
            let facet = parts.lifecycle.as_deref_mut().expect("lifecycle slot");
            let forked = facet.fork_active().expect("fork ok");
            assert!(!forked.parent_label.is_empty());
            assert!(!forked.fork_label.is_empty());
            assert!(forked.sync.session_id.is_some());
            assert_eq!(forked.sync.messages.len(), 1);
            assert_eq!(forked.sync.workspace, tmpdir.path());
        }
        let child_id = app
            .current_session_id
            .clone()
            .expect("fork switches session");
        assert_ne!(child_id, parent_id);

        let manager =
            codewhale_engine::session_manager::SessionManager::default_location().unwrap();
        let parent = manager.load_session(&parent_id).expect("parent loadable");
        let child = manager.load_session(&child_id).expect("child loadable");
        assert_eq!(parent.messages.len(), 1, "parent history preserved");
        assert_eq!(
            child.metadata.parent_session_id.as_deref(),
            Some(parent_id.as_str())
        );
        assert_eq!(child.metadata.forked_from_message_count, Some(1));
    }

    #[test]
    fn lifecycle_adapter_explicit_fork_reports_spawn_depth_and_preserves_source() {
        let tmpdir = TempDir::new().unwrap();
        let _lock = crate::test_support::lock_test_env();
        let _home = lifecycle_home_guard(&tmpdir);
        let mut app = lifecycle_test_app(&tmpdir);
        app.api_messages_mut().push(user_message("parent turn"));
        {
            let mut bundle = app.command_contexts();
            let mut parts = bundle.parts();
            let facet = parts.lifecycle.as_deref_mut().expect("lifecycle slot");
            let saved = facet.save_session(None).expect("save into managed dir");
            assert!(!saved.truncated_id.is_empty());
        }
        let parent_id = app
            .current_session_id
            .clone()
            .expect("save sets session id");
        let source_len = {
            let manager =
                codewhale_engine::session_manager::SessionManager::default_location().unwrap();
            manager
                .load_session(&parent_id)
                .expect("saved parent")
                .messages
                .len()
        };
        app.add_message(HistoryCell::System {
            content: "another conversation".to_string(),
        });
        let config = codewhale_runtime::config::Config::default();
        {
            let mut bundle = app.command_contexts_with_config(Some(&config));
            let mut parts = bundle.parts();
            let facet = parts.lifecycle.as_deref_mut().expect("lifecycle slot");
            let forked = facet.fork_from(&parent_id).expect("explicit fork ok");
            assert_eq!(forked.spawn_depth, 1);
            assert_eq!(
                forked.parent_label,
                codewhale_engine::session_manager::truncate_id(&parent_id)
            );
            assert_eq!(forked.sync.messages.len(), 1);
        }
        assert!(matches!(
            app.history.as_slice(),
            [HistoryCell::User { content }] if content == "parent turn"
        ));
        let manager =
            codewhale_engine::session_manager::SessionManager::default_location().unwrap();
        let reloaded = manager
            .load_session(&parent_id)
            .expect("source still loadable");
        assert_eq!(
            reloaded.messages.len(),
            source_len,
            "source history never rewritten by forking"
        );
    }

    #[test]
    fn lifecycle_adapter_new_session_is_all_or_nothing_when_work_state_is_busy() {
        let tmpdir = TempDir::new().unwrap();
        let _lock = crate::test_support::lock_test_env();
        let _home = lifecycle_home_guard(&tmpdir);
        let mut app = lifecycle_test_app(&tmpdir);
        app.current_session_id = Some("current-session".to_string());
        app.api_messages_mut().push(user_message("work"));
        let todos = app.todos.clone();
        let _held = todos.try_lock().expect("hold todos lock");

        {
            let mut bundle = app.command_contexts();
            let mut parts = bundle.parts();
            let facet = parts.lifecycle.as_deref_mut().expect("lifecycle slot");
            let err = facet
                .fresh_session(true, None, None)
                .expect_err("busy work state");
            assert!(err.contains("Work state is busy"), "{err}");
        }
        assert_eq!(app.api_messages.len(), 1);
        assert_eq!(app.current_session_id.as_deref(), Some("current-session"));
    }

    #[test]
    fn lifecycle_adapter_new_session_blocks_unsent_input_without_force() {
        let tmpdir = TempDir::new().unwrap();
        let _lock = crate::test_support::lock_test_env();
        let _home = lifecycle_home_guard(&tmpdir);
        let mut app = lifecycle_test_app(&tmpdir);
        app.current_session_id = Some("old-session".to_string());
        app.input = "draft text".to_string();
        {
            let mut bundle = app.command_contexts();
            let mut parts = bundle.parts();
            let facet = parts.lifecycle.as_deref_mut().expect("lifecycle slot");
            let err = facet.fresh_session(false, None, None).expect_err("blocker text");
            assert!(err.contains("/new --force"), "{err}");
        }
        assert_eq!(app.input, "draft text");
        assert_eq!(app.current_session_id.as_deref(), Some("old-session"));

        {
            let mut bundle = app.command_contexts();
            let mut parts = bundle.parts();
            let facet = parts.lifecycle.as_deref_mut().expect("lifecycle slot");
            let ok = facet
                .fresh_session(true, None, None)
                .expect("force prepares a new session");
            assert_eq!(app.current_session_id.as_deref(), Some("old-session"));
            assert_eq!(app.input, "draft text");
            assert_ne!(ok.sync.session_id.as_deref(), Some("old-session"));
            assert!(!ok.truncated_id.is_empty());
            assert!(ok.sync.messages.is_empty());
        }
    }

    #[test]
    fn lifecycle_adapter_load_validates_shape_without_applying_state() {
        let tmpdir = TempDir::new().unwrap();
        let _lock = crate::test_support::lock_test_env();
        let _home = lifecycle_home_guard(&tmpdir);
        let mut app = lifecycle_test_app(&tmpdir);
        app.api_messages_mut().push(user_message("checkpoint"));
        let save_path = tmpdir.path().join("checkpoint.json");
        {
            let mut bundle = app.command_contexts();
            let mut parts = bundle.parts();
            let facet = parts.lifecycle.as_deref_mut().expect("lifecycle slot");
            facet
                .save_session(Some(save_path.display().to_string()))
                .expect("seed session file");
        }
        let before = app.api_messages.clone();
        {
            let mut bundle = app.command_contexts();
            let mut parts = bundle.parts();
            let facet = parts.lifecycle.as_deref_mut().expect("lifecycle slot");
            let missing = facet
                .load_session("does-not-exist.json")
                .expect_err("missing file");
            assert!(missing.contains("Failed to read session file"), "{missing}");
            let bad = tmpdir.path().join("bad.json");
            std::fs::write(&bad, "not json").unwrap();
            let parse = facet
                .load_session(bad.display().to_string().as_str())
                .expect_err("invalid json");
            assert!(parse.contains("Failed to parse session file"), "{parse}");
            let oversized = tmpdir.path().join("oversized.json");
            std::fs::File::create(&oversized)
                .unwrap()
                .set_len(MAX_LOAD_SESSION_BYTES + 1)
                .unwrap();
            let limit = facet
                .load_session(oversized.display().to_string().as_str())
                .expect_err("oversized file");
            assert!(
                limit.contains(&format!(
                    "over the {MAX_LOAD_SESSION_BYTES}-byte load limit"
                )),
                "{limit}"
            );
            let resolved = facet
                .load_session(save_path.display().to_string().as_str())
                .expect("valid session resolves");
            assert_eq!(resolved, save_path);
        }
        assert_eq!(
            app.api_messages, before,
            "no state applied by /load delegate"
        );
    }

    #[test]
    fn lifecycle_adapter_picker_archive_and_prune_behavior() {
        let tmpdir = TempDir::new().unwrap();
        let _lock = crate::test_support::lock_test_env();
        let _home = lifecycle_home_guard(&tmpdir);
        let mut app = lifecycle_test_app(&tmpdir);
        let before_kind = app.view_stack.top_kind();
        {
            let mut bundle = app.command_contexts();
            let mut parts = bundle.parts();
            let facet = parts.lifecycle.as_deref_mut().expect("lifecycle slot");
            facet.open_picker(None);
            facet.open_picker(Some("pick-me".to_string()));
        }
        {
            let mut bundle = app.command_contexts();
            let mut parts = bundle.parts();
            let facet = parts.lifecycle.as_deref_mut().expect("lifecycle slot");
            facet.save_session(None).expect("seed archive target");
        }
        let archived_id = app.current_session_id.clone().unwrap();
        {
            let mut bundle = app.command_contexts();
            let mut parts = bundle.parts();
            let facet = parts.lifecycle.as_deref_mut().expect("lifecycle slot");
            let receipt = facet.set_archived(&archived_id, true).expect("archive ok");
            assert_eq!(
                receipt.truncated_id,
                codewhale_engine::session_manager::truncate_id(&archived_id)
            );
            assert!(!receipt.title.is_empty());
            let restored = facet.set_archived(&archived_id, false).expect("restore ok");
            assert_eq!(restored.truncated_id, receipt.truncated_id);
            let pruned = facet.prune_sessions(36500).expect("prune runs");
            assert_eq!(pruned, 0, "no inactive session older than the window");
        }
        assert_ne!(
            app.view_stack.top_kind(),
            before_kind,
            "picker pushed a view"
        );
        let manager =
            codewhale_engine::session_manager::SessionManager::default_location().unwrap();
        assert!(
            manager.load_session(&archived_id).is_ok(),
            "active session survives pruning"
        );
    }

    #[test]
    fn lifecycle_adapter_tree_projections_cover_all_states() {
        let tmpdir = TempDir::new().unwrap();
        let _lock = crate::test_support::lock_test_env();
        let _home = lifecycle_home_guard(&tmpdir);

        // No active session.
        let mut no_session_app = lifecycle_test_app(&tmpdir);
        {
            let mut bundle = no_session_app.command_contexts();
            let mut parts = bundle.parts();
            let facet = parts.lifecycle.as_deref_mut().expect("lifecycle slot");
            assert!(matches!(
                facet.tree_body().expect("tree ok"),
                TreeBodyProjection::NoSession
            ));
        }

        // Active session with no messages and no saved journal.
        let mut empty_app = lifecycle_test_app(&tmpdir);
        empty_app.current_session_id = Some("empty-session".to_string());
        {
            let mut bundle = empty_app.command_contexts();
            let mut parts = bundle.parts();
            let facet = parts.lifecycle.as_deref_mut().expect("lifecycle slot");
            assert!(matches!(
                facet.tree_body().expect("tree ok"),
                TreeBodyProjection::EmptySession
            ));
        }

        // Linear transcript before the journal exists.
        let mut linear_app = lifecycle_test_app(&tmpdir);
        linear_app.current_session_id = Some("linear-session".to_string());
        linear_app
            .api_messages_mut()
            .push(user_message("first message with a long tail"));
        {
            let mut bundle = linear_app.command_contexts();
            let mut parts = bundle.parts();
            let facet = parts.lifecycle.as_deref_mut().expect("lifecycle slot");
            match facet.tree_body().expect("tree ok") {
                TreeBodyProjection::Linear { rendered } => {
                    assert!(rendered.contains("Active branch (linear"), "{rendered}");
                    assert!(rendered.contains("[0]"), "{rendered}");
                }
                other => panic!("expected Linear projection, got {other:?}"),
            }
        }

        // Journal projection once the session is saved with messages.
        let mut journal_app = lifecycle_test_app(&tmpdir);
        journal_app
            .api_messages_mut()
            .push(user_message("journaled turn"));
        {
            let mut bundle = journal_app.command_contexts();
            let mut parts = bundle.parts();
            let facet = parts.lifecycle.as_deref_mut().expect("lifecycle slot");
            facet.save_session(None).expect("seed journaled session");
            match facet.tree_body().expect("tree ok") {
                TreeBodyProjection::Journal { rendered } => {
                    assert!(!rendered.is_empty());
                }
                other => panic!("expected Journal projection, got {other:?}"),
            }
        }
    }

    // -------------------------------------------------------------------
    // FEAT-024 Phase 3: SessionControlAdapter tests (Tasks 3.2/3.4/3.6).
    // The bundle borrows `App` for its whole life, so each test scopes the
    // facet (via a bound `parts` value) and re-reads `App` only after
    // dropping it.
    // -------------------------------------------------------------------

    fn control_test_app(tmpdir: &TempDir) -> App {
        lifecycle_test_app(tmpdir)
    }

    fn control_home_guard(tmpdir: &TempDir) -> crate::test_support::EnvVarGuard {
        lifecycle_home_guard(tmpdir)
    }

    fn save_control_session(tmpdir: &TempDir, id: &str) {
        let manager =
            codewhale_engine::session_manager::SessionManager::default_location().unwrap();
        let mut session = codewhale_engine::session_manager::create_saved_session_with_mode(
            &[],
            "deepseek-v4-pro",
            tmpdir.path(),
            0,
            None,
            None,
        );
        session.metadata.id = id.to_string();
        session.metadata.title = "Control Session".to_string();
        manager.save_session(&session).unwrap();
    }

    #[test]
    fn control_relay_projection_maps_authoritative_snapshot() {
        let tmpdir = TempDir::new().unwrap();
        let _lock = crate::test_support::lock_test_env();
        let mut app = control_test_app(&tmpdir);
        app.goal.objective = Some("ship the control slice".to_string());
        app.goal.token_budget = Some(42_000);
        let expected_workspace = app.workspace.display().to_string();
        let expected_mode = app.mode.label().to_string();
        let expected_model = app.model_display_label();

        {
            let mut bundle = app.command_contexts();
            let mut parts = bundle.parts();
            let facet = parts.control.as_deref_mut().expect("control slot");
            let projection = facet.relay_projection();
            assert_eq!(projection.workspace, expected_workspace);
            assert_eq!(projection.mode, expected_mode);
            assert_eq!(projection.model, expected_model);
            assert_eq!(
                projection.goal_objective.as_deref(),
                Some("ship the control slice")
            );
            assert_eq!(projection.goal_token_budget, Some(42_000));
            assert_eq!(
                projection.compact_template.trim(),
                codewhale_engine::prompts::COMPACT_TEMPLATE.trim()
            );
            assert_eq!(
                projection.handoff_path,
                codewhale_engine::prompts::HANDOFF_RELATIVE_PATH
            );
            assert!(matches!(projection.todos, TodoProjection::Absent));
            assert!(matches!(projection.plan, PlanProjection::Absent));
        }

        // Plan state held by another owner -> busy state is represented,
        // never a panic or lock wait.
        {
            let plan_state = app.plan_state.clone();
            let guard = plan_state.try_lock().unwrap();
            {
                let mut bundle = app.command_contexts();
                let mut parts = bundle.parts();
                let facet = parts.control.as_deref_mut().expect("control slot");
                assert!(matches!(
                    facet.relay_projection().plan,
                    PlanProjection::Busy
                ));
            }
            drop(guard);
        }

        // Seeded plan sections transport the status label mapping.
        {
            let plan_state = app.plan_state.clone();
            let mut plan = plan_state.try_lock().unwrap();
            plan.update(codewhale_engine::tools::plan::UpdatePlanArgs {
                title: Some("Relay Plan".to_string()),
                plan: vec![codewhale_engine::tools::plan::PlanItemArg {
                    step: "port the control slice".to_string(),
                    status: codewhale_engine::tools::plan::StepStatus::InProgress,
                }],
                ..codewhale_engine::tools::plan::UpdatePlanArgs::default()
            });
        }
        {
            let mut bundle = app.command_contexts();
            let mut parts = bundle.parts();
            let facet = parts.control.as_deref_mut().expect("control slot");
            match facet.relay_projection().plan {
                PlanProjection::Sections(sections) => {
                    assert_eq!(sections.title.as_deref(), Some("Relay Plan"));
                    assert_eq!(sections.items.len(), 1);
                    assert_eq!(sections.items[0].status, PlanStepStatus::InProgress);
                    assert_eq!(sections.items[0].text, "port the control slice");
                }
                other => panic!("expected Sections plan after update, got {other:?}"),
            }
        }
    }

    #[test]
    fn control_hosted_work_target_resolves_and_never_echoes_credentials() {
        let tmpdir = TempDir::new().unwrap();
        let _lock = crate::test_support::lock_test_env();
        let secret = "top-secret-token";
        let mut app = control_test_app(&tmpdir);
        init_control_git_repo(
            tmpdir.path(),
            &format!("https://hunter:{secret}@github.com/codewhale-hq/CodeWhale.git"),
            "main",
        );

        {
            let mut bundle = app.command_contexts();
            let mut parts = bundle.parts();
            let facet = parts.control.as_deref_mut().expect("control slot");
            let target = facet.resolve_hosted_work_target().expect("target");
            assert_eq!(target.repo, "codewhale-hq/CodeWhale");
            assert_eq!(target.branch, "main");
            assert_eq!(
                target.url,
                "https://app.codewhale.net/work?repo=codewhale-hq%2FCodeWhale&branch=main"
            );
            assert!(!target.url.contains(secret));
            assert!(!target.repo.contains(secret));
        }

        // Unsupported host resolves to None.
        init_control_git_repo(tmpdir.path(), "git@gitlab.com:acme/widgets.git", "main");
        {
            let mut bundle = app.command_contexts();
            let mut parts = bundle.parts();
            let facet = parts.control.as_deref_mut().expect("control slot");
            assert_eq!(facet.resolve_hosted_work_target(), None);
        }
    }

    fn init_control_git_repo(dir: &Path, origin: &str, branch: &str) {
        let init = std::process::Command::new("git")
            .args(["init", "--quiet"])
            .arg(dir)
            .status()
            .expect("run git init");
        assert!(init.success());
        let set_origin = std::process::Command::new("git")
            .arg("-C")
            .arg(dir)
            .args(["config", "--local", "remote.origin.url", origin])
            .status()
            .expect("set origin");
        assert!(set_origin.success());
        let set_branch = std::process::Command::new("git")
            .arg("-C")
            .arg(dir)
            .args(["symbolic-ref", "HEAD"])
            .arg(format!("refs/heads/{branch}"))
            .status()
            .expect("set branch");
        assert!(set_branch.success());
    }

    #[test]
    fn control_rename_session_persists_title_and_preserves_order() {
        let tmpdir = TempDir::new().unwrap();
        let _lock = crate::test_support::lock_test_env();
        let _home = control_home_guard(&tmpdir);
        save_control_session(&tmpdir, "rename-1");
        let mut app = control_test_app(&tmpdir);
        app.current_session_id = Some("rename-1".to_string());
        app.capture_session_fixture_source();

        let receipt = {
            let mut bundle = app.command_contexts();
            let mut parts = bundle.parts();
            let facet = parts.control.as_deref_mut().expect("control slot");
            facet.rename_session("Brand New Title").expect("rename ok")
        };
        assert_eq!(receipt.title, "Brand New Title");
        assert_eq!(app.session_title.as_deref(), Some("Brand New Title"));
        let manager =
            codewhale_engine::session_manager::SessionManager::default_location().unwrap();
        let reloaded = manager.load_session("rename-1").unwrap();
        assert_eq!(reloaded.metadata.title, "Brand New Title");

        // The facet exposes the authoritative sanitizer while the portable
        // handler owns empty and length policy.
        let sanitized = {
            let mut bundle = app.command_contexts();
            let mut parts = bundle.parts();
            let facet = parts.control.as_deref_mut().expect("control slot");
            facet.sanitize_session_title("\u{1b}\u{7}\u{200b}")
        };
        assert!(sanitized.is_empty());
        assert_eq!(app.window_title, None);
    }

    #[test]
    fn control_rename_recovers_first_snapshot_from_checkpoint() {
        let tmpdir = TempDir::new().unwrap();
        let _lock = crate::test_support::lock_test_env();
        let _home = control_home_guard(&tmpdir);
        let manager =
            codewhale_engine::session_manager::SessionManager::default_location().unwrap();
        let mut checkpoint = codewhale_engine::session_manager::create_saved_session_with_mode(
            &[],
            "deepseek-v4-pro",
            tmpdir.path(),
            0,
            None,
            None,
        );
        checkpoint.metadata.id = "midturn-1".to_string();
        manager.save_checkpoint(&checkpoint).unwrap();

        let mut app = control_test_app(&tmpdir);
        app.current_session_id = Some("midturn-1".to_string());
        app.capture_session_fixture_source();
        app.api_messages = std::sync::Arc::new(vec![user_message("first turn still streaming")]);

        let receipt = {
            let mut bundle = app.command_contexts();
            let mut parts = bundle.parts();
            let facet = parts.control.as_deref_mut().expect("control slot");
            facet.rename_session("Midturn Rename").expect("rename ok")
        };
        assert_eq!(receipt.title, "Midturn Rename");
        assert_eq!(app.session_title.as_deref(), Some("Midturn Rename"));
        let persisted = manager.load_session("midturn-1").unwrap();
        assert_eq!(persisted.metadata.title, "Midturn Rename");
        assert_eq!(persisted.messages.len(), 1);
    }

    #[test]
    fn control_rename_errors_match_the_baseline() {
        let tmpdir = TempDir::new().unwrap();
        let _lock = crate::test_support::lock_test_env();
        let _home = control_home_guard(&tmpdir);
        let mut app = control_test_app(&tmpdir);
        app.current_session_id = None;
        let err = {
            let mut bundle = app.command_contexts();
            let mut parts = bundle.parts();
            let facet = parts.control.as_deref_mut().expect("control slot");
            facet.rename_session("Anything").unwrap_err()
        };
        assert!(err.contains("No active session"));
    }

    #[test]
    fn control_title_report_set_and_clear_preserve_semantics() {
        let tmpdir = TempDir::new().unwrap();
        let _lock = crate::test_support::lock_test_env();
        let _home = control_home_guard(&tmpdir);
        save_control_session(&tmpdir, "title-1");
        let mut app = control_test_app(&tmpdir);
        app.current_session_id = Some("title-1".to_string());
        app.capture_session_fixture_source();

        // No session window title and no config default -> unset, no source.
        let report = {
            let mut bundle = app.command_contexts();
            let mut parts = bundle.parts();
            let facet = parts.control.as_deref_mut().expect("control slot");
            facet.title_report()
        };
        assert_eq!(report.effective, "unset");
        assert!(matches!(report.source, TitleSource::None));

        // Set a window title: session name untouched, redraw requested.
        {
            let mut bundle = app.command_contexts();
            let mut parts = bundle.parts();
            let facet = parts.control.as_deref_mut().expect("control slot");
            facet
                .set_window_title("parallel-task".to_string())
                .expect("set ok");
        }
        assert_eq!(app.window_title.as_deref(), Some("parallel-task"));
        assert!(app.needs_redraw);
        assert_eq!(
            app.session_title, None,
            "/title never changes the session name"
        );
        let manager =
            codewhale_engine::session_manager::SessionManager::default_location().unwrap();
        let reloaded = manager.load_session("title-1").unwrap();
        assert_eq!(reloaded.window_title.as_deref(), Some("parallel-task"));
        assert_eq!(reloaded.metadata.title, "Control Session");

        // Control-char-only input is normalized to empty before the portable
        // handler applies its exact user-facing validation message.
        let sanitized = {
            let mut bundle = app.command_contexts();
            let mut parts = bundle.parts();
            let facet = parts.control.as_deref_mut().expect("control slot");
            facet.sanitize_session_title("\u{1b}\u{7}\u{200b}")
        };
        assert!(sanitized.is_empty());

        // Clear removes the session-level title.
        {
            let mut bundle = app.command_contexts();
            let mut parts = bundle.parts();
            let facet = parts.control.as_deref_mut().expect("control slot");
            facet.clear_window_title().expect("clear ok");
        }
        assert_eq!(app.window_title, None);
    }

    #[test]
    fn control_resume_gate_picker_and_resolution_routes() {
        let tmpdir = TempDir::new().unwrap();
        let _lock = crate::test_support::lock_test_env();
        let _home = control_home_guard(&tmpdir);
        save_control_session(&tmpdir, "resume-target-1");
        let mut app = control_test_app(&tmpdir);

        // Transition gate mirrors the host state.
        app.is_loading = true;
        {
            let mut bundle = app.command_contexts();
            let mut parts = bundle.parts();
            let facet = parts.control.as_deref_mut().expect("control slot");
            assert!(facet.transition_blocked());
        }
        app.is_loading = false;

        // Bare resume pushes the picker.
        assert!(app.view_stack.is_empty());
        {
            let mut bundle = app.command_contexts();
            let mut parts = bundle.parts();
            let facet = parts.control.as_deref_mut().expect("control slot");
            facet.open_resume_picker();
        }
        assert!(!app.view_stack.is_empty());

        // Full id and prefix resolve to the durable session file.
        let by_id = {
            let mut bundle = app.command_contexts();
            let mut parts = bundle.parts();
            let facet = parts.control.as_deref_mut().expect("control slot");
            facet
                .resolve_resume_source("resume-target-1")
                .expect("resolve ok")
        };
        match by_id {
            ResumeSource::Session {
                load_path,
                truncated_id,
                title,
            } => {
                assert!(load_path.as_ref().is_some_and(|p| p.exists()));
                assert!(!truncated_id.is_empty());
                assert_eq!(title, "Control Session");
            }
            other => panic!("expected Session resolution, got {other:?}"),
        }
        let by_prefix = {
            let mut bundle = app.command_contexts();
            let mut parts = bundle.parts();
            let facet = parts.control.as_deref_mut().expect("control slot");
            facet
                .resolve_resume_source("resume-target")
                .expect("prefix ok")
        };
        assert!(matches!(by_prefix, ResumeSource::Session { .. }));

        // A readable file resolves as the direct-file route.
        let export_file = tmpdir.path().join("session-export.json");
        std::fs::write(&export_file, "{}").unwrap();
        let as_file = {
            let mut bundle = app.command_contexts();
            let mut parts = bundle.parts();
            let facet = parts.control.as_deref_mut().expect("control slot");
            facet
                .resolve_resume_source(&export_file.display().to_string())
                .expect("file ok")
        };
        assert!(matches!(as_file, ResumeSource::File(_)));

        // Unknown input resolves to NotFound with the raw value for the
        // handler's exact fallback message.
        let missing = {
            let mut bundle = app.command_contexts();
            let mut parts = bundle.parts();
            let facet = parts.control.as_deref_mut().expect("control slot");
            facet
                .resolve_resume_source("not-a-real-session-xyz")
                .expect("notfound ok")
        };
        match missing {
            ResumeSource::NotFound { raw, error } => {
                assert_eq!(raw, "not-a-real-session-xyz");
                assert!(!error.is_empty());
            }
            other => panic!("expected NotFound, got {other:?}"),
        }
    }

    #[test]
    fn control_resume_import_rejects_unrecognized_and_applies_foreign() {
        let tmpdir = TempDir::new().unwrap();
        let _lock = crate::test_support::lock_test_env();
        let _home = control_home_guard(&tmpdir);
        let mut app = control_test_app(&tmpdir);

        let bad_file = tmpdir.path().join("not-an-export.json");
        std::fs::write(&bad_file, "not session json at all").unwrap();
        let err = {
            let mut bundle = app.command_contexts();
            let mut parts = bundle.parts();
            let facet = parts.control.as_deref_mut().expect("control slot");
            facet.import_session_file(bad_file).unwrap_err()
        };
        assert!(err.contains("is not a recognized session export"), "{err}");

        // A real export container round-trips through import and mutates the
        // active session atomically.
        let manager =
            codewhale_engine::session_manager::SessionManager::default_location().unwrap();
        let mut source = codewhale_engine::session_manager::create_saved_session_with_mode(
            &[],
            "deepseek-v4-pro",
            tmpdir.path(),
            0,
            None,
            None,
        );
        source.metadata.id = "foreign-source".to_string();
        source.metadata.title = "Foreign Name".to_string();
        let container = source.export_container("foreign");
        let json = serde_json::to_string(&container).expect("serialize container");
        let import_file = tmpdir.path().join("foreign-export.json");
        std::fs::write(&import_file, &json).unwrap();

        // This window is on a non-default route; the import must bind to it.
        app.set_provider_identity_record(
            codewhale_runtime::config::Config::default()
                .resolve_provider_identity(codewhale_config::ProviderKind::Openai.as_str())
                .expect("captured fixture provider"),
        );
        let receipt = {
            let mut bundle = app.command_contexts();
            let mut parts = bundle.parts();
            let facet = parts.control.as_deref_mut().expect("control slot");
            facet.import_session_file(import_file).expect("import ok")
        };
        assert!(!receipt.truncated_id.is_empty());
        assert_eq!(receipt.entry_count, 0);
        assert_eq!(receipt.leaf_display, "(none)");
        let imported_id = app.current_session_id.clone().expect("active session");
        let saved = manager
            .load_session(&imported_id)
            .expect("import persisted");
        // Host import_foreign rebuilds the document with default metadata
        // (fresh id/title), matching the baseline import path exactly.
        assert_eq!(saved.metadata.title, "New Session");
        assert_ne!(saved.metadata.id, "foreign-source");
        assert_eq!(
            saved.metadata.model_provider, "openai",
            "an imported session runs on this window's route, not a default one"
        );
        assert!(
            manager
                .sessions_dir()
                .join(format!("{imported_id}.json"))
                .exists()
        );
    }

    #[test]
    fn control_remote_state_and_routing_are_deterministic() {
        let tmpdir = TempDir::new().unwrap();
        let _lock = crate::test_support::lock_test_env();
        let mut app = control_test_app(&tmpdir);

        // Off state: status line, no link, no browser open.
        {
            let mut bundle = app.command_contexts();
            let mut parts = bundle.parts();
            let facet = parts.control.as_deref_mut().expect("control slot");
            assert_eq!(facet.remote_status(), "Remote control: off");
            assert_eq!(facet.remote_link(), None);
            assert!(matches!(
                facet.remote_browser_open(),
                RemoteOpenOutcome::NoLink
            ));
            assert_eq!(facet.remote_stop_refusal(), None);
        }

        // Start wording distinguishes the active-turn copy.
        app.is_loading = true;
        {
            let mut bundle = app.command_contexts();
            let mut parts = bundle.parts();
            let facet = parts.control.as_deref_mut().expect("control slot");
            assert!(facet.remote_start_info().connecting);
        }
        app.is_loading = false;
        {
            let mut bundle = app.command_contexts();
            let mut parts = bundle.parts();
            let facet = parts.control.as_deref_mut().expect("control slot");
            assert!(!facet.remote_start_info().connecting);
        }

        // A live advertised link composes without spawning a browser.
        app.remote_control.install_live_link_for_test(
            "https://app.codewhale.net/session?run=run-1",
            Some("https://app.codewhale.net/settings"),
        );
        let link = {
            let mut bundle = app.command_contexts();
            let mut parts = bundle.parts();
            let facet = parts.control.as_deref_mut().expect("control slot");
            facet.remote_link().expect("live link")
        };
        assert_eq!(link.url, "https://app.codewhale.net/session?run=run-1");
        assert_eq!(
            link.computer_url.as_deref(),
            Some("https://app.codewhale.net/settings")
        );
    }

    #[test]
    fn control_remote_stop_refusal_guards_active_turns() {
        let tmpdir = TempDir::new().unwrap();
        let _lock = crate::test_support::lock_test_env();
        let mut app = control_test_app(&tmpdir);
        app.remote_control
            .prepare_remote_control_session_journal(
                &tmpdir.path().join("remote-control-journal"),
                "control-test-target",
                "control-test-session",
            )
            .expect("durable remote-control journal");
        app.remote_control
            .activate_prompt("run-1", "turn-1")
            .unwrap();
        let refusal = {
            let mut bundle = app.command_contexts();
            let mut parts = bundle.parts();
            let facet = parts.control.as_deref_mut().expect("control slot");
            facet.remote_stop_refusal().expect("refusal present")
        };
        assert!(refusal.contains("active remote turn"), "{refusal}");
    }

    #[test]
    fn control_browser_open_outcome_mapping_is_exact() {
        let url = "https://app.codewhale.net/session?run=run-9".to_string();
        assert!(matches!(
            map_browser_open_result(url.clone(), true),
            RemoteOpenOutcome::Opened { url: u } if u == url
        ));
        assert!(matches!(
            map_browser_open_result(url.clone(), false),
            RemoteOpenOutcome::LaunchFailed { url: u } if u == url
        ));
    }
}
