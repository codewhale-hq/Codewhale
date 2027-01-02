//! Terminal UI (TUI) module for `DeepSeek` CLI.

// The rendering layer runs inside the alt-screen. Raw stdio prints
// produce the scroll demon (see `runtime_log` for full context). Use
// `tracing::*` for diagnostics — `runtime_log` captures it to disk.
// `ui::run_event_loop` legitimately prints a post-exit resume hint
// AFTER `LeaveAlternateScreen`; that single site uses
// `#[allow(clippy::print_stdout)]` locally.
#![deny(clippy::print_stdout)]
#![deny(clippy::print_stderr)]

// === Submodules ===

pub(crate) mod account_connectors;
pub(crate) mod account_login;
pub(crate) mod account_sync;
pub mod active_cell;
pub(crate) mod agent_board;
pub(crate) mod agent_details;
pub(crate) mod agent_focus;
pub(crate) use codewhale_tui_support::agent_roster;
pub(crate) mod agent_view;
pub mod ambient_life;
pub mod app;
pub mod approval;
pub mod auto_router;
pub mod automation_panel;
mod automation_routing;
pub mod background_finished;
pub mod background_indicator;
pub use codewhale_tui_clipboard as clipboard;
pub use codewhale_tui_support::backtrack;
pub mod color_compat;
pub mod command_palette;
pub mod composer_chrome;
pub mod composer_ui;
pub mod context_inspector;
pub mod context_menu;
pub(crate) mod context_meter;
pub(crate) mod control_socket;
pub(crate) mod conversation_mode;
pub(crate) use codewhale_tui_support::coordination_detail;
pub mod discovery;
pub use codewhale_tui_support::display_refresh;
pub mod external_agent;
pub mod external_editor;
pub mod external_sign_in;
pub mod feedback_picker;
pub use codewhale_tui_support::file_frecency;
pub mod file_mention;
pub mod file_picker;
pub mod file_picker_relevance;
pub mod file_scope_confirm;
pub(crate) mod folder_picker;
pub use codewhale_tui_support::file_tree;
pub mod focus_texture;
pub mod footer_hints;
pub mod footer_ui;
pub use codewhale_tui_support::format_helpers;
pub use codewhale_tui_support::frame_rate_limiter;
pub use codewhale_tui_support::gate_receipts;
pub use codewhale_tui_support::git_mention;
#[cfg(test)]
pub(crate) mod golden_harness;
pub(crate) mod graphics;
pub mod guidance;
pub mod herdr;
pub mod history;
pub(crate) mod history_dates;
pub use codewhale_tui_support::hot_tail;
pub mod hotbar;
pub use codewhale_tui_support::hover_hit;
pub use codewhale_tui_support::hover_layer;
pub(crate) use codewhale_tui_support::image_preview;
pub mod infoline;
pub mod key_actions;
pub mod key_shortcuts;
pub mod launch_resume_confirm;
pub mod live_transcript;
mod mcp_routing;
pub(crate) use codewhale_tui_support::mention_completion;
pub mod model_picker;
pub mod model_wait;
pub use codewhale_tui_support::motion;
pub mod mouse_ui;
mod notices;
pub mod notifications;
pub mod ocean;
pub mod onboarding;
pub(crate) mod open_sessions;
pub mod output_rows_cache;
pub mod pager;
pub mod paste;
pub(crate) mod pending_requests;
pub use codewhale_tui_persistence as persistence_actor;
pub mod pet_watch;
pub mod phase_strip;
pub(crate) mod plan_artifact;
pub(crate) mod plan_handoff;
pub(crate) mod plugin_suggestions;
pub mod prompt_prediction;
pub mod prompt_suggestion;
mod provider_choice;
pub mod provider_picker;
pub mod redaction_gate;
pub(crate) mod saved_agent_picker;
pub mod selection;
pub mod session_boot;
pub mod session_metrics;
pub mod session_picker;
pub(crate) mod session_role;
pub mod settings_picker;
pub mod setup;
mod shell_job_routing;
pub mod shell_key_routing;
pub(crate) mod shore;
pub mod sidebar;
pub mod slash_menu;
pub(crate) mod small_window;
pub mod startup_defaults;
pub mod startup_input;
pub mod streaming_thinking;
mod subagent_routing;
#[cfg(test)]
pub(crate) mod test_support;
pub mod theme_picker;
pub(crate) mod theme_reload;
use codewhale_tui_support::thinking_checkpoint;
mod thread_events;
pub(crate) mod thread_session;
pub(crate) mod thread_start;
pub mod tideline;
mod tool_routing;
pub mod transcript;
pub use codewhale_tui_support::transcript_cache;
pub mod ui;
pub mod underwater;
pub mod user_input;
pub mod views;
pub mod vim_mode;
pub mod whales;
pub mod widgets;
pub mod window_control;
pub mod work_surface;
pub mod workspace_context;
pub mod worktree_manager;
mod worktree_setup_review;

// === Re-exports ===

pub use app::{InitialInput, TuiOptions};
pub use ui::run_tui;
