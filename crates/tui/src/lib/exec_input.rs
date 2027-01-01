use std::io::{self, IsTerminal};
use std::sync::atomic::AtomicBool;

use anyhow::{Context, Result, anyhow, bail};
use codewhale_app_server::exec_agent::{ExecOutputFormat, input_error, write_exec_failure_receipt};
use codewhale_engine::session_manager::{self, SessionManager};
use codewhale_error_taxonomy::ErrorCategory;
use codewhale_localization::{MessageId, resolve_locale, tr};

use super::{
    EXEC_STDIN_GRACE, ExecArgs, MAX_EXEC_PROMPT_BYTES, exec_resume_busy_error,
    exec_resume_load_error, join_prompt_parts, read_capped_text, read_stdin_context,
};

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(super) enum ExecOrigin {
    #[default]
    Exec,
    Resume,
    Fork,
}

pub(super) fn headless_exec_args(
    origin: ExecOrigin,
    selector: Option<String>,
    prompt: &[String],
    resolved_prompt: Option<String>,
) -> Result<ExecArgs> {
    use clap::{Args as _, FromArgMatches as _};
    let mut argv: Vec<String> = vec!["exec".to_string()];
    match selector {
        Some(id) => argv.extend(["--resume".to_string(), id]),
        None => argv.push("--continue".to_string()),
    }
    if !prompt.is_empty() {
        argv.push("--".to_string());
        argv.extend(prompt.iter().cloned());
    }
    let command = ExecArgs::augment_args(clap::Command::new("exec"));
    let matches = command
        .try_get_matches_from(argv)
        .map_err(|error| anyhow!(error.to_string()))?;
    let mut args =
        ExecArgs::from_arg_matches(&matches).map_err(|error| anyhow!(error.to_string()))?;
    args.origin = origin;
    args.resolved_prompt = resolved_prompt;
    Ok(args)
}

pub(super) async fn read_fork_prompt(source_id: &str, prompt: &[String]) -> Result<String> {
    let args = headless_exec_args(ExecOrigin::Fork, Some(source_id.to_string()), prompt, None)?;
    tokio::task::spawn_blocking(move || resolve_exec_prompt(&args))
        .await
        .context("prompt reader stopped unexpectedly")?
}

pub(super) fn resolve_exec_prompt(args: &ExecArgs) -> Result<String> {
    read_exec_prompt(args).map_err(input_error)
}

fn read_exec_prompt(args: &ExecArgs) -> Result<String> {
    if let Some(prompt) = &args.resolved_prompt {
        return Ok(prompt.clone());
    }
    let Some(path) = &args.prompt_file else {
        return resolve_argv_or_piped_prompt(args);
    };
    let prompt = if path.as_os_str() == "-" {
        if args.parent_death_watch {
            bail!("--parent-death-watch owns stdin; pass the prompt with --prompt-file <PATH>");
        }
        let stdin = io::stdin();
        if stdin.is_terminal() {
            bail!("--prompt-file - reads stdin, but stdin is a terminal; pipe the prompt in.");
        }
        read_capped_text(stdin.lock(), MAX_EXEC_PROMPT_BYTES, "exec prompt on stdin")?
    } else {
        let file = std::fs::File::open(path)
            .with_context(|| format!("failed to open --prompt-file {}", path.display()))?;
        read_capped_text(file, MAX_EXEC_PROMPT_BYTES, "--prompt-file")
            .with_context(|| format!("failed to read --prompt-file {}", path.display()))?
    };
    if prompt.trim().is_empty() {
        let source = if path.as_os_str() == "-" {
            "stdin".to_string()
        } else {
            path.display().to_string()
        };
        bail!("exec prompt from {source} is empty");
    }
    Ok(prompt)
}

fn resolve_argv_or_piped_prompt(args: &ExecArgs) -> Result<String> {
    let argv = join_prompt_parts(&args.prompt);
    if args.parent_death_watch || io::stdin().is_terminal() {
        if argv.trim().is_empty() {
            return Err(missing_prompt(
                args,
                "missing exec prompt; pass it as arguments, --prompt-file, or a pipe",
            ));
        }
        return Ok(argv);
    }
    let piped = if argv.trim().is_empty() {
        read_capped_text(
            io::stdin().lock(),
            MAX_EXEC_PROMPT_BYTES,
            "exec prompt on stdin",
        )?
    } else {
        match read_stdin_context(EXEC_STDIN_GRACE)? {
            Some(piped) => piped,
            None => {
                eprintln!(
                    "note: stdin produced no data within {}s; running with the prompt argument alone. To wait for a slow producer, pipe the prompt too: {{ echo \"<prompt>\"; cmd; }} | codewhale exec.",
                    EXEC_STDIN_GRACE.as_secs()
                );
                String::new()
            }
        }
    };
    if argv.trim().is_empty() {
        if piped.trim().is_empty() {
            return Err(missing_prompt(args, "exec prompt from stdin is empty"));
        }
        return Ok(piped);
    }
    if piped.trim().is_empty() {
        return Ok(argv);
    }
    Ok(format!("{argv}\n\n{piped}"))
}

fn missing_prompt(args: &ExecArgs, exec_message: &str) -> anyhow::Error {
    let (command, example) = match (args.origin, args.resume.is_some()) {
        (ExecOrigin::Exec, _) => return anyhow!(exec_message.to_string()),
        (ExecOrigin::Resume, true) => (
            "codewhale resume",
            "codewhale exec --resume <SESSION_ID> \"<PROMPT>\"",
        ),
        (ExecOrigin::Resume, false) => {
            ("codewhale resume", "codewhale exec --continue \"<PROMPT>\"")
        }
        (ExecOrigin::Fork, _) => (
            "codewhale fork",
            "echo \"<PROMPT>\" | codewhale fork <SESSION_ID>",
        ),
    };
    if let Some(id) = &args.resume
        && id != "latest"
        && let Err(error) = check_local_session(id)
    {
        return anyhow::Error::from(error).context(exec_resume_load_error(id));
    }
    anyhow!(
        tr(resolve_locale("auto"), MessageId::SessionNeedsTerminal)
            .replace("{command}", command)
            .replace("{example}", example)
    )
}

fn check_local_session(selector: &str) -> io::Result<()> {
    let root = codewhale_runtime::artifacts::artifact_sessions_root()
        .ok_or_else(|| io::Error::other("could not locate the sessions directory"))?;
    let manager = SessionManager::open_read_only(root)?.ok_or(io::ErrorKind::NotFound)?;
    manager
        .resolve_recoverable_session_id_prefix(selector)
        .map(|_| ())
        .map_err(|error| io::Error::from(error.kind()))
}

#[cfg(any(not(unix), test))]
pub(super) fn receive_stdin(
    started: std::sync::mpsc::Receiver<()>,
    result: std::sync::mpsc::Receiver<Result<Option<String>>>,
    grace: std::time::Duration,
) -> Result<Option<String>> {
    let stopped = || io::Error::other("stdin reader stopped unexpectedly");
    match started.recv_timeout(grace) {
        Ok(()) => result.recv().map_err(|_| stopped())?,
        Err(std::sync::mpsc::RecvTimeoutError::Timeout) => Ok(None),
        Err(std::sync::mpsc::RecvTimeoutError::Disconnected) => Err(stopped().into()),
    }
}

pub(super) fn load_exec_resume_session(session_id: &str) -> Result<session_manager::SavedSession> {
    match SessionManager::default_location()
        .context("could not open session manager for resume")?
        .attach_session_by_prefix(session_id)
    {
        Ok((recovery, lease)) => {
            lease.commit();
            Ok(recovery.session)
        }
        Err(error) if error.kind() == io::ErrorKind::ResourceBusy => {
            bail!(exec_resume_busy_error(session_id))
        }
        Err(error) => {
            let unknown = matches!(
                error.kind(),
                io::ErrorKind::NotFound | io::ErrorKind::InvalidInput
            );
            let error = anyhow::Error::from(error).context(exec_resume_load_error(session_id));
            Err(if unknown { input_error(error) } else { error })
        }
    }
}

pub(super) fn write_usage_failure(args: &[String], error: &clap::Error) {
    use clap::error::ErrorKind;
    if matches!(
        error.kind(),
        ErrorKind::DisplayHelp
            | ErrorKind::DisplayVersion
            | ErrorKind::DisplayHelpOnMissingArgumentOrSubcommand
    ) {
        return;
    }
    let Some((json, format)) = requested_exec_output(args) else {
        return;
    };
    let text = error.to_string();
    let message = text
        .split("\n\n")
        .next()
        .unwrap_or_default()
        .trim()
        .trim_start_matches("error: ");
    if let Err(error) = write_exec_failure_receipt(
        &AtomicBool::new(false),
        json,
        format,
        "agent",
        "",
        message,
        Some(ErrorCategory::InvalidInput),
    ) {
        tracing::warn!(%error, "exec failure receipt could not be written");
    }
}

fn requested_exec_output(args: &[String]) -> Option<(bool, ExecOutputFormat)> {
    let start = args.iter().position(|arg| arg == "exec")? + 1;
    let options: Vec<&str> = args[start..]
        .iter()
        .map(String::as_str)
        .take_while(|arg| *arg != "--")
        .collect();
    let stream = options.contains(&"--output-format=stream-json")
        || options
            .windows(2)
            .any(|pair| pair == ["--output-format", "stream-json"]);
    if stream {
        Some((false, ExecOutputFormat::StreamJson))
    } else if options.contains(&"--json") {
        Some((true, ExecOutputFormat::Text))
    } else {
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn threaded_stdin_preserves_io_failures_and_distinguishes_timeouts() {
        use codewhale_app_server::exec_agent::exec_failure_category;
        use std::sync::mpsc::channel;
        use std::time::Duration;

        let (pending, started) = channel();
        let (tx, result) = channel();
        assert_eq!(
            receive_stdin(started, result, Duration::ZERO).unwrap(),
            None
        );
        drop((pending, tx));
        for kind in [
            None,
            Some(io::ErrorKind::Other),
            Some(io::ErrorKind::InvalidData),
        ] {
            let (ready, started) = channel();
            let (tx, result) = channel();
            ready.send(()).unwrap();
            if let Some(kind) = kind {
                tx.send(Err(io::Error::from(kind).into())).unwrap();
            }
            drop(tx);
            let error = receive_stdin(started, result, Duration::ZERO).unwrap_err();
            let category = exec_failure_category(&input_error(error));
            assert_eq!(
                category,
                (kind == Some(io::ErrorKind::InvalidData)).then_some(ErrorCategory::InvalidInput)
            );
        }
        let (ready, started) = channel();
        let (_tx, result) = channel();
        drop(ready);
        let error = receive_stdin(started, result, Duration::ZERO).unwrap_err();
        assert_eq!(exec_failure_category(&input_error(error)), None);
    }

    #[test]
    fn usage_receipts_follow_the_requested_exec_format() {
        let format = |line: &str| {
            let args: Vec<String> = line.split(' ').map(str::to_string).collect();
            requested_exec_output(&args).map(|(json, format)| {
                assert_ne!(json, format == ExecOutputFormat::StreamJson);
                json
            })
        };
        assert_eq!(format("codewhale exec --json --bogus hi"), Some(true));
        assert_eq!(
            format("codewhale exec --output-format stream-json --bogus"),
            Some(false)
        );
        assert_eq!(
            format("codewhale exec --output-format=stream-json --json"),
            Some(false)
        );
        assert_eq!(format("codewhale exec --bogus"), None);
        assert_eq!(format("codewhale exec --bogus -- --json"), None);
        assert_eq!(format("codewhale sessions --json"), None);
    }
}
