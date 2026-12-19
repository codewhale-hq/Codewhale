//! Third-party harness integrations owned by Codewhale, split out of the
//! terminal UI crate so integration changes no longer rebuild the TUI.
//!
//! Every integration here is an adapter around another tool's *documented*
//! seams. Codewhale keeps ownership of provider/model selection, permissions,
//! credentials, and lifecycle authority; the integrated surface never becomes
//! a second scheduler or an authority bypass.

pub mod cli;
pub mod commands;
pub mod dsh;
