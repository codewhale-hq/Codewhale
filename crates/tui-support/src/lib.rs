//! Terminal-independent support utilities split out of `codewhale-tui`.
//!
//! Each module here is self-contained, carries its own tests, and can be built
//! and verified without compiling the full terminal UI crate.

pub mod agent_roster;
pub mod approval;
pub mod backtrack;
pub mod color_scale;
pub mod coordination_detail;
pub mod display_refresh;
pub mod file_frecency;
pub mod file_tree;
pub mod format_helpers;
pub mod frame_rate_limiter;
pub mod gate_receipts;
pub mod git_mention;
pub mod history_constants;
pub mod hot_tail;
pub mod hover_hit;
pub mod hover_layer;
pub mod image_preview;
pub mod latex_render;
pub mod mention_completion;
pub mod motion;
pub mod pet_sim;
pub mod route_save_prompt;
pub mod settings_picker;
pub mod setup_persistence;
pub mod thinking_checkpoint;
pub mod transcript_cache;
