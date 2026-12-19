//! Terminal-independent support utilities split out of `codewhale-tui`.
//!
//! Each module here is self-contained, carries its own tests, and can be built
//! and verified without compiling the full terminal UI crate.

pub mod agent_roster;
pub mod backtrack;
pub mod coordination_detail;
pub mod file_frecency;
pub mod file_tree;
pub mod format_helpers;
pub mod frame_rate_limiter;
pub mod gate_receipts;
pub mod git_mention;
pub mod image_preview;
pub mod mention_completion;
pub mod thinking_checkpoint;
pub mod transcript_cache;
