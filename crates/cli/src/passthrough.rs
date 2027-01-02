use anyhow::{Result, bail};

use crate::{Cli, Commands, set_tui_env};

#[derive(Debug, clap::Args)]
pub(crate) struct CloudArgs {
    /// Run this conversation on a cloud computer in your Codewhale account.
    /// Quitting leaves it running; `codewhale resume <ID>` opens it again.
    #[arg(long, conflicts_with_all = [
        "continue_session", "resume", "session_id", "conversation_mode", "role", "agent",
        "agent_transport"
    ])]
    pub cloud: bool,
}

pub(crate) fn root_tui_passthrough(cli: &Cli) -> Result<Vec<String>> {
    let mut forwarded = Vec::new();
    if cli.cloud.cloud {
        forwarded.push("--cloud".to_string());
    }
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

pub(crate) fn launches_external_agent(passthrough: &[String]) -> bool {
    let prompt_flag = match passthrough.first().map(String::as_str) {
        Some("exec") => "--",
        Some(first) if first.starts_with("--") => "--prompt",
        _ => return false,
    };
    let mut args = passthrough
        .iter()
        .map(String::as_str)
        .take_while(|arg| *arg != "--" && *arg != prompt_flag);
    while let Some(arg) = args.next() {
        let agent = match arg {
            "--agent" => args.next(),
            _ => arg.strip_prefix("--agent="),
        };
        if agent.is_some_and(|agent| !agent.trim().is_empty()) {
            return true;
        }
    }
    false
}

pub(crate) fn forward_launch_model(cli: &Cli, passthrough: &[String]) {
    let agent = launches_external_agent(passthrough);
    set_tui_env(
        codewhale_config::CLI_AGENT_MODEL_ENV,
        cli.model.as_deref().filter(|_| agent).unwrap_or_default(),
    );
    if let Some(model) = cli.model.as_deref().filter(|_| !agent) {
        set_tui_env("CODEWHALE_MODEL", model);
    }
}

pub(crate) fn launch_options(cli: &Cli) -> codewhale_engine::runtime_options::RuntimeOptions {
    let options = &cli.runtime_options;
    let mut launch = options.clone();
    launch.launch_flags = [
        (cli.provider.is_some(), "--provider"),
        (cli.model.is_some(), "--model"),
        (cli.api_key.is_some(), "--api-key"),
        (cli.base_url.is_some(), "--base-url"),
        (cli.approval_policy.is_some(), "--approval-policy"),
        (cli.sandbox_mode.is_some(), "--sandbox-mode"),
        (options.permission_mode.is_some(), "--permission-mode"),
        (options.yolo, "--full-access"),
        (options.max_subagents.is_some(), "--max-subagents"),
        (cli.verbosity.is_some(), "--verbosity"),
        (cli.log_level.is_some(), "--log-level"),
        (cli.telemetry.is_some(), "--telemetry"),
        (options.config.is_some(), "--config"),
        (options.profile.is_some(), "--profile"),
        (options.workspace.is_some(), "--workspace"),
        (options.no_project_config, "--no-project-config"),
        (!options.enable.is_empty(), "--enable"),
        (!options.disable.is_empty(), "--disable"),
        (options.fresh, "--fresh"),
        (options.skip_onboarding, "--skip-onboarding"),
        (options.mouse_capture, "--mouse-capture"),
        (options.no_mouse_capture, "--no-mouse-capture"),
    ]
    .into_iter()
    .filter(|(given, _)| *given)
    .map(|(_, flag)| flag)
    .collect();
    launch
}

pub(crate) fn refuse_unused_launch_flags(cli: &Cli, command: Option<&Commands>) -> Result<()> {
    if cli.role.is_some() && command.is_some_and(|command| !matches!(command, Commands::Exec(_))) {
        bail!(
            "--role starts a new conversation. Use it with `codewhale` or `codewhale exec`, not with another command."
        );
    }
    if cli.cloud.cloud && command.is_some() {
        bail!(
            "--cloud starts a conversation. Use it as `codewhale --cloud \"task\"`, not with another command."
        );
    }
    if let Some(flag) = unused_in_the_cloud(cli, command) {
        bail!(codewhale_tui::cloud_flag_refusal(&flag));
    }
    Ok(())
}

fn unused_in_the_cloud(cli: &Cli, command: Option<&Commands>) -> Option<String> {
    let resumed = |id: &String| codewhale_tui::names_a_cloud_session(id.trim());
    let (resumes, extra) = match command {
        None if cli.cloud.cloud => (false, None),
        None => {
            let id = cli.resume.as_ref().or(cli.session_id.as_ref())?;
            if !resumed(id) {
                return None;
            }
            let prompted = cli.prompt_flag.is_some() || !cli.prompt.is_empty();
            (true, prompted.then(|| "--prompt".to_string()))
        }
        Some(Commands::Resume(args)) if args.args.iter().any(resumed) => {
            let extra = args.args.iter().find(|arg| !resumed(arg));
            (
                true,
                extra.map(|arg| {
                    if arg.starts_with('-') {
                        arg.clone()
                    } else {
                        format!("{arg:?}")
                    }
                }),
            )
        }
        Some(_) => return None,
    };
    let options = &cli.runtime_options;
    let always = [
        (cli.sandbox_mode.is_some(), "--sandbox-mode"),
        (cli.approval_policy.is_some(), "--approval-policy"),
        (options.yolo, "--full-access (--yolo)"),
        (options.permission_mode.is_some(), "--permission-mode"),
        (cli.api_key.is_some(), "--api-key"),
        (cli.base_url.is_some(), "--base-url"),
        (options.workspace.is_some() && !resumes, "--workspace"),
        (options.max_subagents.is_some(), "--max-subagents"),
        (!options.enable.is_empty(), "--enable"),
        (!options.disable.is_empty(), "--disable"),
        (options.remote_control, "--remote-control"),
    ];
    let on_resume = [
        (cli.provider.is_some(), "--provider"),
        (cli.model.is_some(), "--model"),
        (cli.conversation_mode.is_some(), "--conversation-mode"),
        (cli.role.is_some(), "--role"),
        (cli.agent.is_some(), "--agent"),
        (cli.agent_transport.is_some(), "--agent-transport"),
    ];
    always
        .into_iter()
        .chain(on_resume.into_iter().filter(|_| resumes))
        .find(|(given, _)| *given)
        .map(|(_, flag)| flag.to_string())
        .or(extra)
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
    fn only_agent_sessions_take_the_launch_model_for_the_agent() {
        for (passthrough, expected) in [
            (&["--agent", "a"][..], true),
            (&["--agent", "a", "--prompt", "hi"], true),
            (&["exec", "--agent", "a", "hi"], true),
            (&["exec", "--agent=a", "hi"], true),
            (&["exec", "--agent", " ", "hi"], false),
            (&["exec", "--agent=", "hi"], false),
            (&["exec", "--", "--agent", "a"], false),
            (&["exec", "hi"], false),
            (&["--prompt", "--agent"], false),
            (&["--remote-control"], false),
            (&["fleet", "run", "--agent", "a"], false),
            (&[], false),
        ] {
            let passthrough: Vec<String> = passthrough.iter().map(|arg| arg.to_string()).collect();
            assert_eq!(
                launches_external_agent(&passthrough),
                expected,
                "{passthrough:?}"
            );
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
                refuse_unused_launch_flags(&cli, command.as_ref()).is_err(),
                refused,
                "{argv:?}"
            );
        }
    }

    #[test]
    fn cloud_starts_a_new_conversation_with_or_without_a_task() {
        for (argv, forwarded) in [
            (&["codewhale", "--cloud"][..], &["--cloud"][..]),
            (
                &["codewhale", "--cloud", "Fix the build"],
                &["--cloud", "--prompt", "Fix the build"],
            ),
            (
                &["codewhale", "--cloud", "-p", "Fix the build"],
                &["--cloud", "--prompt", "Fix the build"],
            ),
        ] {
            let cli = Cli::try_parse_from(argv).expect("parse");
            assert_eq!(root_tui_passthrough(&cli).unwrap(), forwarded, "{argv:?}");
            assert!(refuse_unused_launch_flags(&cli, None).is_ok());
        }
        for argv in [
            &["codewhale", "--cloud", "--continue"][..],
            &["codewhale", "--cloud", "--resume", "abc"],
            &["codewhale", "--cloud", "--agent", "opencode"],
            &["codewhale", "--cloud", "--role", "reviewer"],
        ] {
            assert!(Cli::try_parse_from(argv).is_err(), "{argv:?}");
        }
        let mut cli = Cli::try_parse_from(["codewhale", "--cloud", "doctor"]).expect("parse");
        let command = cli.command.take();
        assert!(refuse_unused_launch_flags(&cli, command.as_ref()).is_err());
    }

    fn refusal(argv: &[&str]) -> Option<String> {
        let mut cli = Cli::try_parse_from(argv).expect("parse");
        let command = cli.command.take();
        refuse_unused_launch_flags(&cli, command.as_ref())
            .err()
            .map(|error| error.to_string())
    }

    const CLOUD_ID: &str = "00000000-0000-4000-8000-00000000c10d";

    #[test]
    fn a_flag_the_cloud_cannot_honour_is_refused_in_one_line() {
        for flag in [
            &["--sandbox-mode", "read-only"][..],
            &["--approval-policy", "never"],
            &["--yolo"],
            &["--api-key", "test-value"],
            &["--base-url", "http://127.0.0.1:9"],
            &["--max-subagents", "2"],
            &["--enable", "x"],
            &["--disable", "x"],
        ] {
            for launch in [
                &["--cloud", "Fix it"][..],
                &["--resume", CLOUD_ID],
                &["resume", CLOUD_ID],
            ] {
                let argv = [&["codewhale"], flag, launch].concat();
                let text = refusal(&argv).unwrap_or_else(|| panic!("{argv:?} was accepted"));
                assert!(text.contains(flag[0]), "{argv:?}: {text}");
                assert!(
                    !text.contains('\n') && !text.contains("test-value"),
                    "{text}"
                );
            }
            assert_eq!(refusal(&[&["codewhale"], flag].concat()), None);
        }
    }

    #[test]
    fn a_cloud_resume_refuses_what_only_a_start_uses() {
        for flag in [["--model", "x"], ["--provider", "deepseek"]] {
            let start = [&["codewhale"], &flag[..], &["--cloud", "Fix it"]].concat();
            assert_eq!(refusal(&start), None);
            let resume = [&["codewhale"], &flag[..], &["resume", CLOUD_ID]].concat();
            assert!(refusal(&resume).unwrap().contains(flag[0]));
        }
        assert!(refusal(&["codewhale", "--workspace", "/", "--cloud", "Fix it"]).is_some());
        for allowed in [CLOUD_ID, "800596e6"] {
            let args = ["codewhale", "--workspace", "/", "resume", allowed];
            assert_eq!(refusal(&args), None);
        }
        assert_eq!(
            refusal(&["codewhale", "--yolo", "resume", "800596e6"]),
            None
        );
        assert!(refusal(&["codewhale", "resume", CLOUD_ID, "Fix it"]).is_some());
        assert!(refusal(&["codewhale", "-p", "Fix it", "--resume", CLOUD_ID]).is_some());
        assert_eq!(refusal(&["codewhale", "resume", CLOUD_ID]), None);
        assert_eq!(refusal(&["codewhale", "--yolo", "resume", "--last"]), None);
    }
}
