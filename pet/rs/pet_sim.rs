//! Compatibility entry point: the product owns the single Rust implementation.
#[path = "../../crates/tui-support/src/pet_sim.rs"]
mod shared;
pub use self::shared::*;
