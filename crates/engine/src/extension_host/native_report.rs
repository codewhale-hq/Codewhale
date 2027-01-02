use serde::{Deserialize, Serialize};

use codewhale_config::{OwnerRef, PluginAuthority};

use super::registry::{OwnerRegistry, OwnerState};
use super::{ExtensionHostManager, bounded_diagnostic};

const MAX_INACTIVE_PARTS: usize = 64;

/// A named part of a plugin that did not start, while the rest of it runs.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(test, derive(schemars::JsonSchema))]
pub struct InactivePart {
    pub part: String,
    pub reason: String,
}

/// What a plugin's code registered, and what of it is not running and why.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
pub struct NativeServiceReport {
    pub state: &'static str,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub reason: Option<String>,
    pub tools: Vec<String>,
    pub commands: Vec<String>,
    pub hooks: Vec<String>,
    pub mcp_servers: Vec<String>,
    pub inactive: Vec<InactivePart>,
}

fn sorted(names: impl Iterator<Item = String>) -> Vec<String> {
    let mut names = names.collect::<Vec<_>>();
    names.sort();
    names.dedup();
    names
}

impl OwnerRegistry {
    pub(super) fn note_inactive(&mut self, owner: &OwnerRef, parts: Vec<InactivePart>) {
        if let Some(entry) = self.owner_entry_mut(owner) {
            let room = MAX_INACTIVE_PARTS.saturating_sub(entry.inactive.len());
            entry
                .inactive
                .extend(parts.into_iter().take(room).map(|part| InactivePart {
                    part: bounded_diagnostic(part.part),
                    reason: bounded_diagnostic(part.reason),
                }));
        }
    }

    pub(super) fn native_service_status(
        &self,
        authority: &PluginAuthority,
    ) -> (&'static str, Option<String>) {
        let entry = match self.route_owner(authority) {
            Ok(entry) => entry,
            Err(state) => return (state, None),
        };
        match entry.map(|entry| &entry.state) {
            Some(OwnerState::Active) => ("active", None),
            Some(OwnerState::Activating) => ("activating", None),
            Some(OwnerState::Failed(reason)) => {
                ("failed", Some(bounded_diagnostic(reason.clone())))
            }
            Some(OwnerState::Faulted(reason)) => {
                ("faulted", Some(bounded_diagnostic(reason.clone())))
            }
            Some(OwnerState::Revoked) => ("revoked", None),
            None => ("not_started", None),
        }
    }

    fn native_service_report(&self, authority: &PluginAuthority) -> NativeServiceReport {
        let (state, reason) = self.native_service_status(authority);
        let mut report = NativeServiceReport {
            state,
            reason,
            ..NativeServiceReport::default()
        };
        let Ok(Some(entry)) = self.route_owner(authority) else {
            return report;
        };
        report.inactive.clone_from(&entry.inactive);
        let own = |owner: &OwnerRef| *owner == entry.owner;
        report.tools = sorted(
            self.live_tools()
                .into_iter()
                .filter(|tool| own(&tool.owner))
                .map(|tool| tool.name),
        );
        report.commands = sorted(
            self.live_commands()
                .into_iter()
                .filter(|command| own(&command.owner))
                .map(|command| command.name),
        );
        report.hooks = sorted(
            self.live_hooks()
                .into_iter()
                .filter(|hook| own(&hook.owner))
                .map(|hook| hook.event),
        );
        report.mcp_servers = sorted(
            self.live_mcp()
                .into_iter()
                .filter(|server| own(&server.owner))
                .map(|server| server.name),
        );
        report
    }
}

impl ExtensionHostManager {
    #[must_use]
    pub fn native_service_report(&self, authority: &PluginAuthority) -> NativeServiceReport {
        self.shared
            .registry
            .lock()
            .expect("registry lock")
            .native_service_report(authority)
    }
}
