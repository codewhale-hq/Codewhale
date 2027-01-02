//! Federated plugin marketplace catalog parsing (#5311).
//!
//! Parses real published catalog schemas — Kimi, Claude, Codex, and the
//! native Codewhale format — into one normalized candidate model with
//! per-entry fault isolation, provenance that never grants trust, and
//! install plans that say honestly whether Codewhale can fetch a source.
//!
pub mod document;
pub mod parsers;
pub mod remote;
pub mod store;
#[cfg(test)]
mod tests;
pub mod types;
