use codewhale_command_contract::handler::CommandHandler;
use codewhale_command_contract::metadata::{CommandInfo, RegisterCommand};
use codewhale_command_contract::outcome::{CoreNavigationAction, CoreNavigationCommandResult};

pub const COMMAND_INFO: CommandInfo = CommandInfo {
    name: "dashboard",
    aliases: &["board"],
    usage: "/dashboard",
    description_key: "cmd_dashboard_description",
};

pub struct DashboardCmd;

impl RegisterCommand<CoreNavigationCommandResult> for DashboardCmd {
    fn info() -> &'static CommandInfo {
        &COMMAND_INFO
    }

    fn handler() -> CommandHandler<CoreNavigationCommandResult> {
        CommandHandler::Pure(|_| {
            CoreNavigationCommandResult::action(CoreNavigationAction::OpenAgentBoard)
        })
    }
}
