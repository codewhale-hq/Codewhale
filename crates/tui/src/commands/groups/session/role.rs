//! `/role` command — report or install the conversation-scoped role.
//!
//! The role is resolved and installed by the host, which owns the workspace and
//! the engine handle: this handler only parses the request and emits the
//! action. `/role` with no argument reports the current role; `/role <id>`
//! installs one, which the host accepts only before the first turn.

use super::CommandResult;
use codewhale_command_contract::handler::{CommandContexts, CommandHandler};
use codewhale_command_contract::metadata::{
    CommandInfo as ContractInfo, RegisterCommand as ContractRegisterCommand,
};
use codewhale_command_contract::outcome::SessionAction;

pub(in crate::commands) struct RoleCmd;

pub(in crate::commands) const CONTRACT_INFO: ContractInfo = ContractInfo {
    name: "role",
    aliases: &[],
    usage: "/role [<id>]",
    description_key: "cmd_role_description",
};

impl ContractRegisterCommand<CommandResult> for RoleCmd {
    fn info() -> &'static ContractInfo {
        &CONTRACT_INFO
    }
    fn handler() -> CommandHandler<CommandResult> {
        // The handler reads no host facet: the workspace and engine handle live
        // in the host action executor, not in a command context.
        CommandHandler::Contextual {
            capabilities: codewhale_command_contract::handler::CommandCapabilities::NONE,
            handler: role_contextual,
        }
    }
}

pub(in crate::commands) fn role_contextual(
    _contexts: CommandContexts<'_>,
    arg: Option<&str>,
) -> CommandResult {
    let role_id = arg
        .map(str::trim)
        .filter(|id| !id.is_empty())
        .map(str::to_string);
    CommandResult::action(SessionAction::SetSessionRole { role_id })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bare_role_reports_and_named_role_installs() {
        let report = role_contextual(CommandContexts::empty(), None);
        assert!(matches!(
            report.action,
            Some(SessionAction::SetSessionRole { role_id: None })
        ));

        let install = role_contextual(CommandContexts::empty(), Some("  reviewer  "));
        match install.action {
            Some(SessionAction::SetSessionRole { role_id }) => {
                assert_eq!(role_id.as_deref(), Some("reviewer"));
            }
            other => panic!("unexpected action: {other:?}"),
        }

        let blank = role_contextual(CommandContexts::empty(), Some("   "));
        assert!(matches!(
            blank.action,
            Some(SessionAction::SetSessionRole { role_id: None })
        ));
    }
}
