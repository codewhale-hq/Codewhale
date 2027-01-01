use super::*;

pub(super) fn setup_is_status_report(args: &TuiPassthroughArgs) -> bool {
    args.args.iter().any(|arg| arg == "--status")
}

pub(super) fn command_runs_startup_migration(command: Option<&Commands>) -> bool {
    match command {
        Some(Commands::Exec(args)) => {
            !codewhale_config::ephemeral_sessions::exec_is_ephemeral(&args.args)
        }
        Some(Commands::Doctor(_)) => false,
        Some(Commands::Setup(args)) => !setup_is_status_report(args),
        Some(Commands::Config(args)) => !telemetry_inspect::is_read_only(&args.command),
        Some(Commands::Auth(args)) => !matches!(
            &args.command,
            AuthCommand::Status {
                diagnostic: true,
                ..
            }
        ),
        _ => true,
    }
}
