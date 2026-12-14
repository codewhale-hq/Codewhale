//! Agent Fleet control plane — local-first manager, ledger, and workers.

pub use crate::external_agents::{acp, cli_agent};
pub mod agents;
pub mod alerts;
pub mod artifacts;
pub mod build;
pub mod capability_badges;
pub mod control;
pub mod exact;
pub mod executor;
pub use executor::{FleetWorkerLaunchReceipt, FleetWorkerLaunchRequest, FleetWorkerLauncher};
pub mod host;
pub mod identity;
pub mod ledger;
#[cfg(all(test, unix))]
mod link_tests;
pub mod manager;
pub mod members;
pub mod native_executor;
pub mod outcome;
pub use native_executor::NativeFleetExecutor;
pub mod placement;
pub mod profile;
pub mod project_context;
pub mod roster;
pub mod scheduler;
pub mod scout;
pub mod store;
pub mod tailnet;
pub mod task_spec;
pub mod worker_runtime;
