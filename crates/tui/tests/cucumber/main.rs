//! Consolidated harness for Gherkin/Cucumber runners.
//!
//! Cucumber (`cucumber = "0.23"`) registers steps per `World` type via
//! inventory. Each `World` is scoped to its own `mod`, so merging the six
//! feature runners into one binary keeps `cargo test -p codewhale-tui
//! tool_lifecycle` etc. filtering via the module path while cutting six link
//! jobs to one. See `crates/tui/tests/README.md`.

#[path = "../support/binary.rs"]
mod binary;

#[cfg(all(unix, feature = "long-running-tests"))]
#[path = "../support/loopback_model_host.rs"]
mod loopback_model_host;

#[cfg(all(unix, feature = "long-running-tests"))]
#[path = "../support/qa_harness/mod.rs"]
mod qa_harness;

#[cfg(all(unix, feature = "long-running-tests"))]
mod active_composer_pointer_pty;
#[cfg(all(unix, feature = "long-running-tests"))]
mod automations_editor_pty;
#[cfg(all(unix, feature = "long-running-tests"))]
mod cloud_session_pty;
#[cfg(all(unix, feature = "long-running-tests"))]
mod config_theme_nav_pty;
#[cfg(all(unix, feature = "long-running-tests"))]
mod contextual_tips_pty;
#[cfg(all(unix, feature = "long-running-tests"))]
mod conversation_mode_pty;
mod core_session_command_extraction;
#[cfg(all(unix, feature = "long-running-tests"))]
mod creator_acceptance;
mod directory_listing_acceptance;
mod epic_acceptance_harness;
mod eval_smoke_acceptance;
#[cfg(all(unix, feature = "long-running-tests"))]
mod external_agent_model_pty;
#[cfg(all(unix, feature = "long-running-tests"))]
mod first_run_pty;
#[cfg(all(unix, feature = "long-running-tests"))]
mod launch_card_pty;
#[cfg(all(unix, feature = "long-running-tests"))]
mod offline_queue_pty;
#[cfg(all(unix, feature = "long-running-tests"))]
mod plugin_create_pty;
mod plugin_e2e_acceptance;
#[cfg(all(unix, feature = "long-running-tests"))]
mod search_text_pty;
#[cfg(all(unix, feature = "long-running-tests"))]
mod thinking_stream_pty;
mod tool_lifecycle_acceptance;
#[cfg(all(unix, feature = "long-running-tests"))]
mod work_bar_keys_pty;
