use anyhow::{Result, bail};

use crate::{Cli, Commands};

pub(crate) fn root_tui_passthrough(cli: &Cli) -> Result<Vec<String>> {
    let mut forwarded = Vec::new();
    if cli.continue_session {
        forwarded.push("--continue".to_string());
    }
    let resume_session_id = cli
        .resume
        .as_deref()
        .or(cli.session_id.as_deref())
        .map(str::trim);
    if resume_session_id.is_some_and(str::is_empty) {
        // A shell expanding an unset variable -- `codewhale --resume
        // "$SESSION_ID"` -- must not quietly become a fresh session. The user
        // asked to resume; starting new loses the session they meant, and the
        // mistake is invisible until the history is gone.
        bail!(
            "--resume/--session-id needs a session id, but got an empty value \
             (an unset shell variable?). Use `codewhale --continue` to resume \
             the most recent session."
        );
    }
    if let Some(session_id) = resume_session_id {
        forwarded.push("--resume".to_string());
        forwarded.push(session_id.to_string());
    }
    if let Some(mode) = cli.conversation_mode.as_deref() {
        forwarded.push("--conversation-mode".to_string());
        forwarded.push(mode.to_string());
    }
    if let Some(role) = cli.role.as_deref() {
        forwarded.push("--role".to_string());
        forwarded.push(role.to_string());
    }
    if let Some(agent) = cli.agent.as_deref() {
        forwarded.push("--agent".to_string());
        forwarded.push(agent.to_string());
    }
    if let Some(transport) = cli.agent_transport.as_deref() {
        forwarded.push("--agent-transport".to_string());
        forwarded.push(transport.to_string());
    }

    let prompt =
        cli.prompt_flag
            .iter()
            .chain(cli.prompt.iter())
            .fold(String::new(), |mut acc, part| {
                if !acc.is_empty() {
                    acc.push(' ');
                }
                acc.push_str(part);
                acc
            });
    if !prompt.is_empty() {
        if cli.continue_session {
            bail!(
                "`codewhale --continue` resumes the interactive TUI. Use `codewhale exec --continue <PROMPT>` to continue a session non-interactively."
            );
        }
        if let Some(session_id) = resume_session_id {
            bail!(
                "`codewhale --resume {session_id}` resumes the interactive TUI. Use `codewhale exec --resume {session_id} <PROMPT>` to continue a session non-interactively."
            );
        }
        forwarded.push("--prompt".to_string());
        forwarded.push(prompt);
    }

    Ok(forwarded)
}

pub(crate) fn forward_root_exec_flags(cli: &Cli, exec_args: &mut Vec<String>) {
    for (flag, value) in [
        ("--agent", cli.agent.as_deref()),
        ("--agent-transport", cli.agent_transport.as_deref()),
        ("--role", cli.role.as_deref()),
    ] {
        let assigned = format!("{flag}=");
        if let Some(value) = value
            && !exec_args
                .iter()
                .any(|arg| arg == flag || arg.starts_with(&assigned))
        {
            exec_args.insert(1, value.to_string());
            exec_args.insert(1, flag.to_string());
        }
    }
}

pub(crate) fn refuse_unused_role(cli: &Cli, command: Option<&Commands>) -> Result<()> {
    if cli.role.is_some() && command.is_some_and(|command| !matches!(command, Commands::Exec(_))) {
        bail!(
            "--role starts a new conversation. Use it with `codewhale` or `codewhale exec`, not with another command."
        );
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use clap::Parser as _;

    fn exec_args(argv: &[&str], own: &[&str]) -> Vec<String> {
        let cli = Cli::try_parse_from(argv).expect("parse");
        let mut args: Vec<String> = std::iter::once("exec")
            .chain(own.iter().copied())
            .map(str::to_string)
            .collect();
        forward_root_exec_flags(&cli, &mut args);
        args
    }

    #[test]
    fn a_role_before_exec_reaches_exec_unless_exec_names_its_own() {
        let argv = ["codewhale", "--role", "reviewer", "exec", "hi"];
        assert_eq!(
            exec_args(&argv, &["hi"]),
            ["exec", "--role", "reviewer", "hi"]
        );
        for own in [&["--role", "builder", "hi"][..], &["--role=builder", "hi"]] {
            assert_eq!(exec_args(&argv, own)[1..], own.to_vec());
        }
    }

    #[test]
    fn a_role_is_refused_where_nothing_would_use_it() {
        for (argv, refused) in [
            (&["codewhale", "--role", "reviewer"][..], false),
            (&["codewhale", "--role", "reviewer", "exec", "hi"], false),
            (&["codewhale", "--role", "reviewer", "doctor"], true),
            (&["codewhale", "doctor"], false),
        ] {
            let mut cli = Cli::try_parse_from(argv).expect("parse");
            let command = cli.command.take();
            assert_eq!(
                refuse_unused_role(&cli, command.as_ref()).is_err(),
                refused,
                "{argv:?}"
            );
        }
    }
}
