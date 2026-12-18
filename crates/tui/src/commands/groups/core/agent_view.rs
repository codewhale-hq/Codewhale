use codewhale_command_contract::handler::CommandHandler;
use codewhale_command_contract::metadata::{CommandInfo, RegisterCommand};
use codewhale_command_contract::outcome::{CoreNavigationAction, CoreNavigationCommandResult};

pub const COMMAND_INFO: CommandInfo = CommandInfo {
    name: "view",
    aliases: &["agent-view"],
    usage: "/view",
    description_key: "cmd_view_description",
};

pub struct AgentViewCmd;

impl RegisterCommand<CoreNavigationCommandResult> for AgentViewCmd {
    fn info() -> &'static CommandInfo {
        &COMMAND_INFO
    }

    fn handler() -> CommandHandler<CoreNavigationCommandResult> {
        CommandHandler::Pure(|_| {
            CoreNavigationCommandResult::action(CoreNavigationAction::OpenAgentView)
        })
    }
}
