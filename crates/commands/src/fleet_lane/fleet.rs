use codewhale_command_contract::fleet_lane::{
    ControlOperationHelp, FleetAction, FleetHistory, FleetReview, FleetReviewKind,
    FleetRouteSaveKind, FleetUsageKind,
};
use codewhale_command_contract::handler::{CommandCapabilities, CommandContexts, CommandHandler};
use codewhale_command_contract::metadata::{CommandInfo, RegisterCommand};
use codewhale_command_contract::model_setup::resolve_action;
use codewhale_command_contract::outcome::CommandResult;

const PRIMARY_USAGE: &str = "/fleet [<task>|on|off|board|status|watch|changes|checks|resources|select|build|builds|compare|restore|reopen|members|setup|teams|workers|context|help]";

const BUILD_USAGE: &str = "/fleet build <run-id>  ·  /fleet build --run <custom-id>";

const COMMAND_INFO: CommandInfo = CommandInfo {
    name: "fleet",
    aliases: &[],
    usage: PRIMARY_USAGE,
    description_key: "cmd_fleet_description",
};

pub struct FleetCmd;

impl<A: TryFrom<FleetAction>> RegisterCommand<CommandResult<A>> for FleetCmd
where
    A::Error: std::fmt::Display,
{
    fn info() -> &'static CommandInfo {
        &COMMAND_INFO
    }

    fn handler() -> CommandHandler<CommandResult<A>> {
        CommandHandler::Contextual {
            capabilities: CommandCapabilities::FLEET,
            handler: fleet,
        }
    }
}

fn split_verb(arg: Option<&str>) -> Option<(&str, Option<&str>)> {
    let rest = arg.map(str::trim).filter(|value| !value.is_empty())?;
    Some(match rest.split_once(char::is_whitespace) {
        Some((verb, tail)) => (verb, Some(tail.trim())),
        None => (rest, None),
    })
}

fn generated_run_id(id: &str) -> bool {
    id.strip_prefix("fleet-").is_some_and(|suffix| {
        suffix.len() == 8
            && suffix
                .bytes()
                .all(|b| b.is_ascii_digit() || matches!(b, b'a'..=b'f'))
    })
}

fn review_request(verb: &str, target: Option<&str>) -> Result<FleetReview, &'static str> {
    const USAGE: &str = "/fleet status|changes|checks [<run-id>] [--task <id>] [--page <number>] [--details] · /fleet watch|resources [<run-id>] · /fleet select <run-id>";
    let kind = match verb {
        "changes" => FleetReviewKind::Changes,
        "resources" => FleetReviewKind::Resources,
        "watch" => FleetReviewKind::Watch,
        "checks" => FleetReviewKind::Checks,
        "select" => FleetReviewKind::Select,
        _ => FleetReviewKind::Status,
    };
    let mut request = FleetReview {
        page: None,
        kind,
        run_id: None,
        task: None,
        details: false,
    };
    let mut args = target.unwrap_or_default().split_whitespace();
    while let Some(part) = args.next() {
        match part {
            "--page" if request.page.is_none() => {
                request.page = Some(args.next().ok_or(USAGE)?.parse().map_err(|_| USAGE)?);
            }
            "--details" if !request.details => request.details = true,
            "--task" if request.task.is_none() => {
                request.task = Some(
                    args.next()
                        .filter(|id| !id.starts_with('-'))
                        .ok_or(USAGE)?
                        .to_owned(),
                );
            }
            "--run" if request.run_id.is_none() => {
                request.run_id = Some(
                    args.next()
                        .filter(|id| !id.starts_with('-'))
                        .ok_or(USAGE)?
                        .to_owned(),
                );
            }
            id if !id.starts_with('-') && request.run_id.is_none() => {
                request.run_id = Some(id.to_owned())
            }
            _ => return Err(USAGE),
        }
    }
    if (kind == FleetReviewKind::Select && request.run_id.is_none())
        || (matches!(
            kind,
            FleetReviewKind::Select | FleetReviewKind::Watch | FleetReviewKind::Resources
        ) && (request.task.is_some() || request.page.is_some() || request.details))
    {
        return Err(USAGE);
    }
    Ok(request)
}

fn history_request(verb: &str, target: Option<&str>) -> Result<FleetHistory, &'static str> {
    const USAGE: &str = "/fleet builds [<run-id>] [--json] · /fleet compare <full-id> <full-id> [--json] · /fleet restore <full-id>";
    let mut args = target
        .unwrap_or_default()
        .split_whitespace()
        .take(5)
        .collect::<Vec<_>>();
    let json = args.last() == Some(&"--json");
    if json {
        args.pop();
    }
    let full_id = |id: &str| {
        id.len() == 64
            && id
                .bytes()
                .all(|b| b.is_ascii_digit() || matches!(b, b'a'..=b'f'))
    };
    match (verb, args.as_slice()) {
        ("builds", []) => Ok(FleetHistory::Builds { run_id: None, json }),
        ("builds", [id]) if generated_run_id(id) => Ok(FleetHistory::Builds {
            run_id: Some((*id).to_owned()),
            json,
        }),
        ("builds", ["--run", id]) if !id.starts_with('-') => Ok(FleetHistory::Builds {
            run_id: Some((*id).to_owned()),
            json,
        }),
        ("compare", [before, after]) if full_id(before) && full_id(after) => {
            Ok(FleetHistory::Compare {
                before: (*before).to_owned(),
                after: (*after).to_owned(),
                json,
            })
        }
        ("restore", [id]) if !json && full_id(id) => Ok(FleetHistory::Restore {
            id: (*id).to_owned(),
        }),
        _ => Err(USAGE),
    }
}

fn history_intent(target: Option<&str>) -> bool {
    target.is_none_or(|input| {
        input.split_whitespace().any(|part| {
            part.starts_with('-')
                || generated_run_id(part)
                || part.len() == 64
                || (part.len() >= 4 && part.bytes().all(|b| b.is_ascii_hexdigit()))
        })
    })
}

fn help_text(operations: &[ControlOperationHelp]) -> String {
    let mut out = format!(
        "Usage: {PRIMARY_USAGE}\n\n\
         Coordinate work with the selected agent in this conversation:\n\
         /fleet opens the Fleet roster menu. /fleet <task> (or mentioning /fleet anywhere in a message) enters coordination mode and starts a coordinated request. /fleet on enters coordination mode; /fleet off exits it. /fleet board opens the live Fleet board and mission view. /fleet members opens the roster — each member's role, model, and access; \
         Enter on a member row opens that member's editor. /fleet setup opens the authoring \
         wizard. /fleet teams (or fleets/saved/manage) switches between named saved teams. \
         /fleet workers (and /subagents) shows sub-agents in the current TUI session only, \
         which is a different set: it does not include durable fleet runs.\n\n\
         Advanced — team model routes (still typed, one level deeper):\n\
         /fleet models lists the selected team's models. \
         /fleet add <provider> <model> [role…] and /fleet remove <provider> <model> edit them.\n\n\
         Advanced — saved routes:\n\
         /fleet save persists the current session route into the selected team's operator. \
         /fleet save-as saves it as a new team.\n\n\
         Shared project context and task board (.codewhale/context/):\n\
         /fleet context [list|read <name>] inspects shared project markdown notes. \
         /fleet board [list|add <title>|claim <id> <owner>|done <id>] manages the local shared task board.\n\n\
         /fleet status <run-id> [--task <id>] [--page <number>] [--details] shows assignments and their checks.\n\
         /fleet watch [<run-id>] follows one mission on the board for up to a minute.\n\
         /fleet resources [<run-id>] shows assignments in progress, recorded tokens and worker samples.\n\
         /fleet select <run-id> remembers a mission for this project. Use --run <id> for custom IDs.\n\
         /fleet changes [<run-id>] [--task <id>] [--page <number>] shows recorded changes for the current attempt.\n\
         /fleet checks [<run-id>] [--task <id>] [--page <number>] shows checks and their outcomes.\n\
         /fleet builds [<run-id>] lists saved builds in this project.\n\
         /fleet compare <full-id> <full-id> shows changes between saved builds.\n\
         /fleet restore <full-id> opens a saved preview without changing project files.\n\
         /fleet reopen rechecks the last prepared build before opening it.\n\
         /fleet build <run-id> previews a finished mission on this computer. \
         For a custom ID, use /fleet build --run <custom-id>. \
         Inspect the build with codewhale fleet build <run-id> --check.\n\n\
         Durable runs — these act on the durable .codewhale/fleet.jsonl ledger for this \
         workspace, the same records `codewhale fleet` reads and writes. the ledger file, \
         saved rosters, and config tables keep the Fleet name:\n",
    );
    for descriptor in operations {
        out.push_str(&format!(
            "\n  {:<30} {:<6} {}\n      CLI: {}\n",
            descriptor.slash_invocation,
            descriptor.authority,
            descriptor.summary,
            descriptor.cli_invocation
        ));
    }
    out
}

fn fleet<A: TryFrom<FleetAction>>(
    mut contexts: CommandContexts<'_>,
    arg: Option<&str>,
) -> CommandResult<A>
where
    A::Error: std::fmt::Display,
{
    let Some((verb, target)) = split_verb(arg) else {
        return resolve_action(FleetAction::OpenRoster, None);
    };
    match verb {
        "save" | "update" => {
            let Some(fleet_ctx) = contexts.take_fleet() else {
                return CommandResult::error("Command capability unavailable: fleet");
            };
            return CommandResult::message(fleet_ctx.save_route(FleetRouteSaveKind::UpdateFleet));
        }
        "save-as" | "saveas" => {
            let Some(fleet_ctx) = contexts.take_fleet() else {
                return CommandResult::error("Command capability unavailable: fleet");
            };
            return CommandResult::message(
                fleet_ctx.save_route(FleetRouteSaveKind::SaveAsNewFleet),
            );
        }
        _ => {}
    }
    match verb {
        "models" | "model" => {
            let Some(fleet_ctx) = contexts.take_fleet() else {
                return CommandResult::error("Command capability unavailable: fleet");
            };
            CommandResult::message(fleet_ctx.fleet_models_text())
        }
        "add" => {
            let mut words = target.unwrap_or_default().split_whitespace();
            let (Some(provider), Some(model)) = (words.next(), words.next()) else {
                let Some(fleet_ctx) = contexts.take_fleet() else {
                    return CommandResult::error("Command capability unavailable: fleet");
                };
                return CommandResult::error(fleet_ctx.usage_text(FleetUsageKind::Add));
            };
            resolve_action(
                FleetAction::AddModel {
                    provider: provider.to_string(),
                    model: model.to_string(),
                    roles: words.map(str::to_string).collect(),
                },
                None,
            )
        }
        "remove" | "rm" | "drop" => {
            let mut words = target.unwrap_or_default().split_whitespace();
            let (Some(provider), Some(model)) = (words.next(), words.next()) else {
                let Some(fleet_ctx) = contexts.take_fleet() else {
                    return CommandResult::error("Command capability unavailable: fleet");
                };
                return CommandResult::error(fleet_ctx.usage_text(FleetUsageKind::Remove));
            };
            resolve_action(
                FleetAction::RemoveModel {
                    provider: provider.to_string(),
                    model: model.to_string(),
                },
                None,
            )
        }
        "members" | "member" | "roster" | "roles" | "role" | "profiles" | "profile"
            if target.is_none() =>
        {
            resolve_action(FleetAction::OpenRoster, None)
        }
        "setup" if target.is_none() || matches!(target, Some("edit" | "new")) => {
            resolve_action(FleetAction::OpenSetup, None)
        }
        "edit" | "new" if target.is_none() => resolve_action(FleetAction::OpenSetup, None),
        "teams" | "team" | "fleets" | "saved" | "manage" if target.is_none() => {
            resolve_action(FleetAction::OpenList, None)
        }
        "workers" | "worker" | "agents" | "subagents" if target.is_none() => {
            let Some(fleet_ctx) = contexts.take_fleet() else {
                return CommandResult::error("Command capability unavailable: fleet");
            };
            match A::try_from(FleetAction::OpenWorkers) {
                Ok(action) => {
                    fleet_ctx.prepare_workers_view();
                    CommandResult::action(action)
                }
                Err(reason) => CommandResult::error(reason.to_string()),
            }
        }
        "help" | "?" if target.is_none() => {
            let Some(fleet_ctx) = contexts.take_fleet() else {
                return CommandResult::error("Command capability unavailable: fleet");
            };
            CommandResult::message(help_text(&fleet_ctx.control_operations()))
        }
        "pod" | "pods" if target.is_none() => CommandResult::error(
            "Unknown /fleet target 'pods'. Use /fleet, /fleet <task>, /fleet off, /fleet board, /fleet members, /fleet setup, /fleet teams, /fleet workers, or /fleet help.",
        ),
        "context" => {
            let Some(fleet_ctx) = contexts.take_fleet() else {
                return CommandResult::error("Command capability unavailable: fleet");
            };
            let outcome = fleet_ctx.run_project_context(target);
            if outcome.is_error {
                CommandResult::error(outcome.rendered)
            } else {
                CommandResult::message(outcome.rendered)
            }
        }
        "on" if target.is_none() => resolve_action(FleetAction::Coordinate(None), None),
        "off" if target.is_none() => resolve_action(FleetAction::EndCoordination, None),
        "reopen" if target.is_none() => resolve_action(FleetAction::Reopen, None),
        "builds" | "compare" | "restore" if history_intent(target) => {
            match history_request(verb, target) {
                Ok(request) => resolve_action(FleetAction::History(request), None),
                Err(usage) => CommandResult::error(usage),
            }
        }
        "status" | "changes" | "checks" | "select" | "watch" | "resources"
            if (verb == "status" && target.is_some())
                || (verb != "status"
                    && split_verb(target).is_none_or(|(token, _)| {
                        token.starts_with('-')
                            || token.strip_prefix("fleet-").is_some_and(|suffix| {
                                (4..=8).contains(&suffix.len())
                                    && suffix.bytes().all(|b| b.is_ascii_hexdigit())
                            })
                    })) =>
        {
            match review_request(verb, target) {
                Ok(request) => resolve_action(FleetAction::Review(request), None),
                Err(usage) => CommandResult::error(usage),
            }
        }
        "build" => match split_verb(target) {
            Some(("--run", Some(id)))
                if !id.starts_with('-') && !id.contains(char::is_whitespace) =>
            {
                resolve_action(FleetAction::Build(id.to_owned()), None)
            }
            Some((id, None)) if generated_run_id(id) => {
                resolve_action(FleetAction::Build(id.to_owned()), None)
            }
            Some((first, tail))
                if !first.starts_with('-')
                    && !generated_run_id(first)
                    && !tail.is_some_and(|args| {
                        args.split_whitespace()
                            .any(|arg| matches!(arg, "--run" | "--check" | "--expect"))
                    }) =>
            {
                resolve_action(
                    FleetAction::Coordinate(arg.map(|value| value.trim().to_owned())),
                    None,
                )
            }
            _ => CommandResult::error(BUILD_USAGE),
        },
        "board" if target.is_none() => resolve_action(FleetAction::OpenMissions, None),
        "board" => {
            let Some(fleet_ctx) = contexts.take_fleet() else {
                return CommandResult::error("Command capability unavailable: fleet");
            };
            let outcome = fleet_ctx.run_project_board(target);
            if outcome.is_error {
                CommandResult::error(outcome.rendered)
            } else {
                CommandResult::message(outcome.rendered)
            }
        }
        other => {
            let Some(fleet_ctx) = contexts.take_fleet() else {
                return CommandResult::error("Command capability unavailable: fleet");
            };
            match fleet_ctx.resolve_control_verb(other) {
                Some(operation) => {
                    let receipt = fleet_ctx.run_control(operation, target);
                    if receipt.is_error {
                        CommandResult::error(receipt.rendered)
                    } else {
                        CommandResult::message(receipt.rendered)
                    }
                }
                None => resolve_action(
                    FleetAction::Coordinate(arg.map(|value| value.trim().to_owned())),
                    None,
                ),
            }
        }
    }
}
