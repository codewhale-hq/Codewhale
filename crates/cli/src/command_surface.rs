//! One command tree for help, completions and the docs manifest.
//!
//! The dispatcher parses a forwarded command only far enough to hand its
//! arguments over. The Engine's own definition supplies what users see.

use std::ffi::OsString;
use std::io::{self, Write};

use anyhow::Result;
use clap::builder::Resettable;
use clap::error::ErrorKind;
use clap::{Arg, ArgMatches, Command, CommandFactory};
use clap_complete::{Shell, generate};

use crate::{
    COMPLETION_BIN_NAME, Cli, Commands, ProvidersArgs, ProvidersCommand, ReviewInitArgs,
    TuiPassthroughArgs, command_with_open_gates, docs_manifest, register_completion_alias,
    run_providers_command, user_facing_command,
};

const DISPATCHER_OPTIONS: &[(&str, &[&str])] = &[
    ("exec", &["config", "profile", "api_key", "base_url"]),
    ("serve", &["yolo"]),
];

const AFTER_OWN_OPTIONS: usize = 998;

fn is_forwarded(command: &Command) -> bool {
    let mut arguments = command.get_arguments();
    arguments
        .next()
        .is_some_and(|arg| arg.get_id() == "args" && arg.is_trailing_var_arg_set())
        && arguments.next().is_none()
}

fn static_name(name: &str) -> &'static str {
    Box::leak(name.to_owned().into_boxed_str())
}

fn adopt(dispatcher: Command, engine: Command, order: usize, shared: Vec<Arg>) -> Command {
    let mut command = engine
        .alias(Resettable::Reset)
        .display_order(order)
        .hide(dispatcher.is_hide_set())
        .args(shared);
    let visible: Vec<&str> = dispatcher.get_visible_aliases().collect();
    for alias in dispatcher.get_all_aliases() {
        command = if visible.contains(&alias) {
            command.visible_alias(static_name(alias))
        } else {
            command.alias(static_name(alias))
        };
    }
    if let Some(about) = dispatcher.get_about() {
        command = command.about(about.clone()).long_about(
            dispatcher
                .get_long_about()
                .cloned()
                .map_or(Resettable::Reset, Resettable::Value),
        );
    }
    if command.get_name() == "review" {
        command = command.subcommand(ReviewInitArgs::command().name("init"));
    }
    if command.has_subcommands() {
        let hint = format!(
            "Run `codewhale {} <COMMAND> --help` for a command's options.",
            command.get_name()
        );
        let help = dispatcher
            .get_after_help()
            .or_else(|| command.get_after_help());
        let text = help.map_or_else(|| hint.clone(), |text| format!("{text}\n\n{hint}"));
        command = command.after_help(text);
    } else if let Some(help) = dispatcher.get_after_help() {
        command = command.after_help(help.clone());
    }
    command
}

pub(crate) fn with_engine_definitions(mut root: Command) -> Command {
    let declared = Cli::command();
    for (order, name) in declared
        .get_subcommands()
        .map(Command::get_name)
        .enumerate()
    {
        let Some(engine) = root
            .find_subcommand(name)
            .filter(|command| is_forwarded(command))
            .and_then(|_| codewhale_tui::forwarded_command(name))
        else {
            continue;
        };
        let ids = DISPATCHER_OPTIONS
            .iter()
            .find(|(command, _)| *command == name)
            .map_or(&[][..], |(_, ids)| ids);
        let shared = declared
            .get_arguments()
            .filter(|arg| arg.is_global_set() || ids.contains(&arg.get_id().as_str()))
            .map(|arg| arg.clone().display_order(AFTER_OWN_OPTIONS))
            .collect();
        root = root.mut_subcommand(name, |dispatcher| adopt(dispatcher, engine, order, shared));
    }
    root
}

pub(crate) fn matches_from(root: Command, argv: &[OsString]) -> Result<ArgMatches, clap::Error> {
    root.clone().try_get_matches_from(argv).map_err(|error| {
        let kind = error.kind();
        if !matches!(kind, ErrorKind::DisplayHelp | ErrorKind::InvalidSubcommand) {
            return error;
        }
        let resolved = with_engine_definitions(root);
        if kind == ErrorKind::InvalidSubcommand && argv.get(1).is_some_and(|word| word == "help") {
            let command = argv[..1].iter().chain(&argv[2..]);
            if let Err(suggestion) = resolved.clone().try_get_matches_from(command)
                && suggestion.kind() == ErrorKind::InvalidSubcommand
            {
                return suggestion;
            }
        }
        resolved
            .try_get_matches_from(argv)
            .err()
            .filter(|resolved| {
                resolved.kind() == ErrorKind::DisplayHelp || kind == ErrorKind::InvalidSubcommand
            })
            .unwrap_or(error)
    })
}

pub(crate) fn parse(argv: &[OsString]) -> ArgMatches {
    matches_from(user_facing_command(), argv).unwrap_or_else(|error| error.exit())
}

fn forwarded(command: &Commands) -> Option<(&'static str, &TuiPassthroughArgs)> {
    Some(match command {
        Commands::Doctor(args) => ("doctor", args),
        Commands::Models(args) => ("models", args),
        Commands::Speech(args) => ("speech", args),
        Commands::Sessions(args) => ("sessions", args),
        Commands::Receipts(args) => ("receipts", args),
        Commands::Resume(args) => ("resume", args),
        Commands::Fork(args) => ("fork", args),
        Commands::Init(args) => ("init", args),
        Commands::Install(args) => ("install", args),
        Commands::Plugins(args) => ("plugins", args),
        Commands::Setup(args) => ("setup", args),
        Commands::Exec(args) => ("exec", args),
        Commands::Fleet(args) => ("fleet", args),
        Commands::Agents(args) => ("agents", args),
        Commands::Review(args) => ("review", args),
        Commands::Eval(args) => ("eval", args),
        Commands::Mcp(args) => ("mcp", args),
        Commands::Features(args) => ("features", args),
        Commands::Integrations(args) => ("integrations", args),
        Commands::Serve(args) => ("serve", args),
        Commands::Sandbox(args) => ("sandbox", args),
        _ => return None,
    })
}

/// Commands that only print what this build knows. They run before staged
/// updates, configuration, migration, credentials and telemetry.
pub(crate) fn run_stateless(command: Option<&Commands>) -> Option<Result<()>> {
    match command? {
        Commands::Completion { shell } => {
            Some(print_quietly(render_completion_script(*shell).as_bytes()))
        }
        Commands::DocsManifest => Some(docs_manifest::print()),
        Commands::Providers(ProvidersArgs {
            command: ProvidersCommand::Export { json },
        }) => Some(run_providers_command(ProvidersArgs {
            command: ProvidersCommand::Export { json: *json },
        })),
        Commands::Review(args) if args.args.first().is_some_and(|word| word == "init") => {
            let argv = std::iter::once("codewhale review init")
                .chain(args.args[1..].iter().map(String::as_str));
            match <ReviewInitArgs as clap::Parser>::try_parse_from(argv) {
                Err(error) if error.kind() == ErrorKind::DisplayHelp => error.exit(),
                _ => None,
            }
        }
        command => {
            let (name, args) = forwarded(command)?;
            let argv: Vec<String> = std::iter::once(name.to_string())
                .chain(args.args.iter().cloned())
                .collect();
            if let Some(outcome) = codewhale_tui::parse_outcome(&argv) {
                if matches!(command, Commands::Resume(_))
                    && !matches!(
                        outcome.kind(),
                        ErrorKind::DisplayHelp | ErrorKind::DisplayVersion
                    )
                    && args
                        .args
                        .iter()
                        .any(|id| codewhale_tui::names_a_cloud_session(id.trim()))
                {
                    return None;
                }
                if matches!(command, Commands::Exec(_)) {
                    codewhale_tui::write_exec_usage_failure(&argv, &outcome);
                }
                outcome.exit();
            }
            None
        }
    }
}

fn print_quietly(bytes: &[u8]) -> Result<()> {
    let mut stdout = io::stdout();
    match stdout.write_all(bytes).and_then(|()| stdout.flush()) {
        Err(error) if error.kind() == io::ErrorKind::BrokenPipe => Ok(()),
        other => other.map_err(Into::into),
    }
}

/// A completion generator offers hidden entries like any other, so the tree
/// handed to it holds only what help would show.
pub(crate) fn visible_tree(command: &Command) -> Command {
    let mut visible = Command::new(static_name(command.get_name()))
        .args(
            command
                .get_arguments()
                .filter(|arg| !arg.is_hide_set())
                .cloned(),
        )
        .subcommands(
            command
                .get_subcommands()
                .filter(|subcommand| !subcommand.is_hide_set())
                .map(visible_tree),
        );
    for alias in command.get_visible_aliases() {
        visible = visible.visible_alias(static_name(alias));
    }
    if let Some(about) = command.get_about() {
        visible = visible.about(about.clone());
    }
    visible
}

pub(crate) fn documented_command() -> Command {
    with_engine_definitions(command_with_open_gates())
}

/// Render the completion script for `shell`, registered for both published
/// command names.
pub(crate) fn render_completion_script(shell: Shell) -> String {
    let mut command = visible_tree(&documented_command()).version(env!("CODEWHALE_BUILD_VERSION"));
    let mut script = Vec::new();
    generate(shell, &mut command, COMPLETION_BIN_NAME, &mut script);
    register_completion_alias(shell, String::from_utf8_lossy(&script).into_owned())
}

#[cfg(test)]
#[path = "command_surface_tests.rs"]
mod tests;
