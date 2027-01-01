//! The Engine command definitions as data, for parsing, help and completions.

use crate::*;

const RECOVERY_COMMANDS: [&str; 2] = ["resume", "fork"];

pub(crate) fn engine_command() -> clap::Command {
    let command = Cli::command();
    let Some(recovery) = command
        .get_arguments()
        .find(|arg| arg.get_id() == "operation_key")
        .map(|arg| arg.clone().hide(false))
    else {
        return command;
    };
    RECOVERY_COMMANDS
        .into_iter()
        .fold(command, |command, name| {
            command.mut_subcommand(name, |sub| sub.arg(recovery.clone()))
        })
}

/// The Engine's own definition of a command the dispatcher forwards.
#[must_use]
pub fn forwarded_command(name: &str) -> Option<clap::Command> {
    engine_command().find_subcommand(name).cloned()
}

/// The help, version or usage error a forwarded command ends in, found without
/// loading configuration or touching state.
#[must_use]
pub fn parse_outcome(args: &[String]) -> Option<clap::Error> {
    let argv: Vec<&str> = std::iter::once("codewhale")
        .chain(args.iter().map(String::as_str))
        .collect();
    parse_cli_args(&argv).err()
}
