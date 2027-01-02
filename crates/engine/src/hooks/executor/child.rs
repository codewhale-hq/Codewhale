use std::io::{Read, Write};
use std::process::{Child, Command, Stdio};
use std::sync::mpsc::{self, Receiver, RecvTimeoutError};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use codewhale_config::hooks::Hook;
use codewhale_runtime::process_tree::{ProcessTree, spawn_contained_std};
use wait_timeout::ChildExt;

use super::{HookExecutor, HookResult, sanitize_hook_label};

/// Largest stdout or stderr prefix retained from one foreground hook. Reader
/// threads continue draining after this cap so a verbose child cannot fill its
/// pipe and deadlock before exit; only the in-memory receipt is clipped.
pub(super) const HOOK_PIPE_CAPTURE_MAX_BYTES: usize = 64 * 1024;

pub(super) const HOOK_PIPE_DRAIN_TIMEOUT: Duration = Duration::from_secs(5);
pub(super) const HOOK_PIPE_SHUTDOWN_TIMEOUT: Duration = Duration::from_millis(250);
/// How long the timeout path waits for the killed child to be reaped.
///
/// The wait after a kill is *bounded* rather than unbounded: `child.wait()`
/// blocks forever if the kill did not take (a `SIGKILL`-immune uninterruptible
/// state on Unix, a `TerminateJobObject` that a protected process survived on
/// Windows), and that turned "this hook has a 30s budget" into a hung turn.
#[cfg(not(windows))]
pub(super) const HOOK_REAP_TIMEOUT: Duration = Duration::from_secs(2);
#[cfg(windows)]
pub(super) const HOOK_REAP_TIMEOUT: Duration = Duration::from_secs(10);
#[cfg(windows)]
pub(super) const WINDOWS_TASKKILL_TIMEOUT: Duration = Duration::from_secs(2);

/// Kill the hook's process tree and wait, briefly, for the corpse.
///
/// Termination is best-effort by nature — the OS owns whether a kill lands.
/// What is guaranteed here is that *this* thread stops waiting: the
/// containment guard is dropped first (which re-signals the Unix process group
/// and closes the kill-on-close Windows Job Object), then the reap gets one
/// bounded window. Returns `false` when the child could not be confirmed dead,
/// so the caller can report the weaker claim instead of asserting cleanup.
pub(super) fn terminate_and_reap(
    hook_name: Option<&str>,
    child: &mut Child,
    process_tree: ProcessTree,
) -> bool {
    terminate_tree(&process_tree, child);
    // Drop before the wait, not after: on Windows this closes the Job Object
    // and is itself a kill, and on Unix it re-signals the group. Waiting first
    // would delay the very thing meant to make the wait short.
    drop(process_tree);
    match child.wait_timeout(HOOK_REAP_TIMEOUT) {
        Ok(Some(_)) => true,
        Ok(None) => {
            tracing::warn!(
                target: "hooks",
                hook = %sanitize_hook_label(hook_name),
                reap_timeout_secs = HOOK_REAP_TIMEOUT.as_secs(),
                "hook process did not exit after its tree was killed; abandoning the reap"
            );
            false
        }
        Err(error) => {
            tracing::warn!(
                target: "hooks",
                hook = %sanitize_hook_label(hook_name),
                %error,
                "failed to reap killed hook process"
            );
            false
        }
    }
}

pub(super) fn spawn_pipe_reader(
    mut pipe: impl Read + Send + 'static,
    worker_name: &str,
) -> std::io::Result<Receiver<String>> {
    let (tx, rx) = mpsc::channel();
    std::thread::Builder::new()
        .name(worker_name.to_string())
        .spawn(move || {
            let mut retained = Vec::with_capacity(HOOK_PIPE_CAPTURE_MAX_BYTES.min(8 * 1024));
            let mut chunk = [0_u8; 8 * 1024];
            let mut truncated = false;
            loop {
                match pipe.read(&mut chunk) {
                    Ok(0) => break,
                    Ok(read) => {
                        let remaining = HOOK_PIPE_CAPTURE_MAX_BYTES.saturating_sub(retained.len());
                        let keep = remaining.min(read);
                        retained.extend_from_slice(&chunk[..keep]);
                        truncated |= keep < read;
                    }
                    Err(error) => {
                        tracing::warn!(target: "hooks", %error, "failed while draining hook pipe");
                        break;
                    }
                }
            }
            let mut output = String::from_utf8_lossy(&retained).into_owned();
            if truncated {
                output.push_str("…[truncated]");
            }
            let _ = tx.send(output);
        })
        .map(|_| rx)
}

pub(super) fn collect_reader(reader: Option<Receiver<String>>, timeout: Duration) -> String {
    let Some(reader) = reader else {
        return String::new();
    };
    match reader.recv_timeout(timeout) {
        Ok(output) => output,
        Err(RecvTimeoutError::Timeout) => {
            tracing::warn!(
                ?timeout,
                "hook pipe reader did not finish after process cleanup"
            );
            String::new()
        }
        Err(RecvTimeoutError::Disconnected) => String::new(),
    }
}

pub(super) fn spawn_stdin_writer(
    mut stdin: std::process::ChildStdin,
    mut bytes: Vec<u8>,
) -> std::io::Result<JoinHandle<()>> {
    std::thread::Builder::new()
        .name("hook-stdin-writer".to_string())
        .spawn(move || {
            bytes.push(b'\n');
            let _ = stdin.write_all(&bytes);
            let _ = stdin.flush();
        })
}

/// Kill a hook's whole process tree (see [`codewhale_runtime::process_tree`]): hooks run
/// through a shell, so killing only the immediate `sh`/`cmd.exe` child can
/// leave the actual hook runtime alive. Falls back to `taskkill /T` on Windows
/// and to the immediate child everywhere.
pub(super) fn terminate_tree(process_tree: &ProcessTree, child: &mut Child) {
    let result = process_tree.kill();
    #[cfg(windows)]
    let result = result.or_else(|_| kill_windows_process_tree(child.id()));
    if let Err(error) = result {
        tracing::warn!(
            ?error,
            "failed to terminate hook process tree; killing immediate child"
        );
        let _ = child.kill();
    }
}

#[cfg(windows)]
pub(super) fn kill_windows_process_tree(pid: u32) -> std::io::Result<()> {
    let mut command = Command::new("taskkill");
    codewhale_util::utils::suppress_console_window(&mut command);
    let pid = pid.to_string();
    let mut child = command
        .args(["/F", "/T", "/PID", pid.as_str()])
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()?;
    let status = wait_for_helper_status(&mut child, WINDOWS_TASKKILL_TIMEOUT)?;
    if status.success() {
        Ok(())
    } else {
        Err(std::io::Error::other(format!(
            "taskkill exited with {status}"
        )))
    }
}

#[cfg(any(windows, test))]
pub(super) fn wait_for_helper_status(
    child: &mut Child,
    timeout: Duration,
) -> std::io::Result<std::process::ExitStatus> {
    match child.wait_timeout(timeout)? {
        Some(status) => Ok(status),
        None => {
            let _ = kill_and_reap_immediate_child(child, HOOK_REAP_TIMEOUT);
            Err(std::io::Error::new(
                std::io::ErrorKind::TimedOut,
                "hook helper did not finish within its timeout",
            ))
        }
    }
}

#[cfg(any(windows, test))]
pub(super) fn kill_and_reap_immediate_child(child: &mut Child, timeout: Duration) -> bool {
    let _ = child.kill();
    matches!(child.wait_timeout(timeout), Ok(Some(_)))
}

/// Spawn a contained hook child.
///
/// Errors returned here are deliberately free of the hook command, the
/// resolved interpreter path, and the OS message: the caller turns them into a
/// user-visible "hook could not answer" receipt, and on Windows a raw spawn
/// error echoes the whole command line back. The detail is logged instead.
pub(super) fn spawn_hook_child(command: &mut Command) -> std::io::Result<(Child, ProcessTree)> {
    let child = spawn_contained_std(command).map_err(|error| {
        tracing::warn!(target: "hooks", %error, "failed to start contained hook process");
        std::io::Error::new(error.kind(), "failed to contain hook process tree")
    })?;
    codewhale_telemetry::local::feature_used(codewhale_telemetry::Feature::Hooks);
    Ok(child)
}

/// A spawn failure rendered without the command, the path, or the OS message.
pub(super) fn spawn_failure_message(error: &std::io::Error) -> String {
    format!("hook process could not be started ({:?})", error.kind())
}

impl HookExecutor {
    pub(super) fn run_child(
        &self,
        hook: &Hook,
        mut command: Command,
        stdin_bytes: Option<Vec<u8>>,
        started: Instant,
        cancel: Option<&tokio_util::sync::CancellationToken>,
    ) -> HookResult {
        let timeout_secs = self.effective_timeout_secs(hook);
        let timeout = Duration::from_secs(timeout_secs);
        // This path always runs the hook in the foreground and awaits it, so
        // `continue_on_error = false` is a live "do not proceed without my
        // answer" for whichever call this result belongs to.
        let strict = !hook.continue_on_error;
        command
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            // A closed pipe is a portable EOF signal through shell layers.
            // Windows cmd/PowerShell can reopen console input when handed
            // NUL, so Stdio::null() is not sufficient when the parent test or
            // terminal still owns a live stdin handle.
            .stdin(Stdio::piped());
        let (mut child, process_tree) = match spawn_hook_child(&mut command) {
            Ok(child) => child,
            Err(e) => {
                // Generic on purpose: this string reaches the deny receipt and
                // the TUI, and a spawn error can otherwise echo the resolved
                // command line or interpreter path back to the transcript.
                tracing::warn!(
                    target: "hooks",
                    hook = %sanitize_hook_label(hook.name.as_deref()),
                    error = %e,
                    "failed to start hook process"
                );
                return HookResult {
                    name: hook.name.clone(),
                    background: false,
                    strict,
                    success: false,
                    exit_code: None,
                    stdout: String::new(),
                    stderr: String::new(),
                    duration: started.elapsed(),
                    error: Some(spawn_failure_message(&e)),
                };
            }
        };

        let stdout_reader = match child
            .stdout
            .take()
            .map(|pipe| spawn_pipe_reader(pipe, "hook-stdout-reader"))
            .transpose()
        {
            Ok(reader) => reader,
            Err(error) => {
                tracing::warn!(
                    target: "hooks",
                    hook = %sanitize_hook_label(hook.name.as_deref()),
                    error_kind = ?error.kind(),
                    "failed to start hook stdout reader"
                );
                terminate_and_reap(hook.name.as_deref(), &mut child, process_tree);
                return HookResult {
                    name: hook.name.clone(),
                    background: false,
                    strict,
                    success: false,
                    exit_code: None,
                    stdout: String::new(),
                    stderr: String::new(),
                    duration: started.elapsed(),
                    error: Some("hook stdout reader could not be started".to_string()),
                };
            }
        };
        let stderr_reader = match child
            .stderr
            .take()
            .map(|pipe| spawn_pipe_reader(pipe, "hook-stderr-reader"))
            .transpose()
        {
            Ok(reader) => reader,
            Err(error) => {
                tracing::warn!(
                    target: "hooks",
                    hook = %sanitize_hook_label(hook.name.as_deref()),
                    error_kind = ?error.kind(),
                    "failed to start hook stderr reader"
                );
                terminate_and_reap(hook.name.as_deref(), &mut child, process_tree);
                let _ = collect_reader(stdout_reader, HOOK_PIPE_SHUTDOWN_TIMEOUT);
                return HookResult {
                    name: hook.name.clone(),
                    background: false,
                    strict,
                    success: false,
                    exit_code: None,
                    stdout: String::new(),
                    stderr: String::new(),
                    duration: started.elapsed(),
                    error: Some("hook stderr reader could not be started".to_string()),
                };
            }
        };
        let _stdin_writer = match (stdin_bytes, child.stdin.take()) {
            (Some(bytes), Some(stdin)) => match spawn_stdin_writer(stdin, bytes) {
                Ok(writer) => Some(writer),
                Err(error) => {
                    tracing::warn!(
                        target: "hooks",
                        hook = %sanitize_hook_label(hook.name.as_deref()),
                        error_kind = ?error.kind(),
                        "failed to start hook stdin writer"
                    );
                    terminate_and_reap(hook.name.as_deref(), &mut child, process_tree);
                    let _ = collect_reader(stdout_reader, HOOK_PIPE_SHUTDOWN_TIMEOUT);
                    let _ = collect_reader(stderr_reader, HOOK_PIPE_SHUTDOWN_TIMEOUT);
                    return HookResult {
                        name: hook.name.clone(),
                        background: false,
                        strict,
                        success: false,
                        exit_code: None,
                        stdout: String::new(),
                        stderr: String::new(),
                        duration: started.elapsed(),
                        error: Some("hook stdin writer could not be started".to_string()),
                    };
                }
            },
            _ => None,
        };

        let deadline = Instant::now().checked_add(timeout);
        let waited = loop {
            if cancel.is_some_and(|token| token.is_cancelled()) {
                break Ok(None);
            }
            let remaining = deadline
                .map(|d| d.saturating_duration_since(Instant::now()))
                .unwrap_or(timeout);
            if remaining.is_zero() {
                break Ok(None);
            }
            match child.wait_timeout(remaining.min(Duration::from_millis(25))) {
                Ok(None) => continue,
                result => break result,
            }
        };
        match waited {
            Ok(Some(status)) => {
                drop(process_tree);
                HookResult {
                    name: hook.name.clone(),
                    background: false,
                    strict,
                    success: status.success(),
                    exit_code: status.code(),
                    stdout: collect_reader(stdout_reader, HOOK_PIPE_DRAIN_TIMEOUT),
                    stderr: collect_reader(stderr_reader, HOOK_PIPE_DRAIN_TIMEOUT),
                    duration: started.elapsed(),
                    error: None,
                }
            }
            Ok(None) => {
                let reaped = terminate_and_reap(hook.name.as_deref(), &mut child, process_tree);
                let _ = collect_reader(stdout_reader, HOOK_PIPE_SHUTDOWN_TIMEOUT);
                let _ = collect_reader(stderr_reader, HOOK_PIPE_SHUTDOWN_TIMEOUT);
                HookResult {
                    name: hook.name.clone(),
                    background: false,
                    strict,
                    success: false,
                    exit_code: None,
                    stdout: String::new(),
                    stderr: String::new(),
                    duration: started.elapsed(),
                    error: Some(
                        if reaped && cancel.is_some_and(|token| token.is_cancelled()) {
                            "Hook cancelled with its turn".to_string()
                        } else if reaped {
                            format!("Hook timed out after {timeout_secs}s")
                        } else {
                            // The gate still did not answer, and now we also cannot
                            // prove the process is gone. Say the weaker thing.
                            "hook could not be reaped after its timeout".to_string()
                        },
                    ),
                }
            }
            Err(e) => {
                tracing::warn!(
                    target: "hooks",
                    hook = %sanitize_hook_label(hook.name.as_deref()),
                    error = %e,
                    "failed to wait for hook process"
                );
                terminate_and_reap(hook.name.as_deref(), &mut child, process_tree);
                let _ = collect_reader(stdout_reader, HOOK_PIPE_SHUTDOWN_TIMEOUT);
                let _ = collect_reader(stderr_reader, HOOK_PIPE_SHUTDOWN_TIMEOUT);
                HookResult {
                    name: hook.name.clone(),
                    background: false,
                    strict,
                    success: false,
                    exit_code: None,
                    stdout: String::new(),
                    stderr: String::new(),
                    duration: started.elapsed(),
                    // Generic on purpose, like the spawn path: an OS wait error
                    // can name the child and reaches the deny receipt.
                    error: Some("Failed to wait for hook".to_string()),
                }
            }
        }
    }
}
