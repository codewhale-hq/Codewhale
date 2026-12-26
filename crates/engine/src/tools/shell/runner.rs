use super::{ExecutionSandboxPolicy, require_native_readonly_execution};
use crate::tools::spec::{ToolContext, ToolError};
use std::ops::{Deref, DerefMut};
use std::path::Path;
use std::time::Duration;

/// A child command together with what its sandbox must check or clean up once
/// the child has ended. Dropping it does that, so it must outlive the child.
#[derive(Debug)]
pub struct SandboxedCommand {
    command: tokio::process::Command,
    sandbox: Option<codewhale_sandbox::ScratchDir>,
}

impl SandboxedCommand {
    /// What the ended child did to Git metadata, to follow its output.
    pub fn sandbox_notice(&mut self) -> Option<String> {
        super::output::sandbox_notice(&mut self.sandbox)
    }

    /// Split the command from its sandbox check, for a child that outlives the
    /// function that starts it.
    pub fn into_parts(
        self,
    ) -> (
        tokio::process::Command,
        Option<codewhale_sandbox::ScratchDir>,
    ) {
        (self.command, self.sandbox)
    }
}

/// `error` with a sandbox notice after its text, when there is one.
pub fn error_with_notice(error: ToolError, notice: Option<&str>) -> ToolError {
    match (error, notice) {
        (error, None) => error,
        (ToolError::ExecutionFailed { message, metadata }, Some(notice)) => {
            ToolError::ExecutionFailed {
                message: format!("{message}{notice}"),
                metadata,
            }
        }
        (ToolError::Cancelled { message }, Some(notice)) => {
            ToolError::cancelled(format!("{message}{notice}"))
        }
        (error, Some(notice)) => ToolError::execution_failed(format!("{error}{notice}")),
    }
}

impl Deref for SandboxedCommand {
    type Target = tokio::process::Command;

    fn deref(&self) -> &Self::Target {
        &self.command
    }
}

impl DerefMut for SandboxedCommand {
    fn deref_mut(&mut self) -> &mut Self::Target {
        &mut self.command
    }
}

/// Build the child for a tool that runs workspace code outside `exec_shell`
/// (gate commands, the cargo test runner). It gets exactly the confinement a
/// shell command gets in this session: the same policy, the same OS sandbox
/// wrapper, and the sanitized child environment. Callers keep their own
/// process-tree containment, timeout and cancellation, and hold the returned
/// value until the child has ended.
///
/// Known limitations: where the platform has no enforcing sandbox configured
/// (Linux without bubblewrap, Windows) a workspace-write policy runs
/// unsandboxed, as it does for `exec_shell`; a read-only policy refuses there.
/// A session whose commands run in an external sandbox backend cannot run
/// these local children at all.
pub fn sandboxed_runner_command(
    context: &ToolContext,
    program: &str,
    args: Vec<String>,
    cwd: &Path,
    timeout: Duration,
) -> std::result::Result<SandboxedCommand, ToolError> {
    if context.sandbox_backend.is_some() {
        return Err(ToolError::not_available(
            "this tool starts a local process, and this session runs commands in an external sandbox; run the command through the shell tool instead",
        ));
    }
    let mut exec_env = context
        .shell_manager
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .prepare_runner(
            program,
            args,
            cwd,
            &context.workspace,
            timeout,
            context.elevated_sandbox_policy.clone(),
        );
    if matches!(exec_env.policy, ExecutionSandboxPolicy::ReadOnly { .. }) {
        require_native_readonly_execution(&exec_env)
            .map_err(|error| ToolError::permission_denied(error.to_string()))?;
    }
    let mut cmd = tokio::process::Command::new(exec_env.program());
    codewhale_util::utils::suppress_tokio_console_window(&mut cmd);
    cmd.args(exec_env.args())
        .current_dir(&exec_env.cwd)
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped());
    // Workspace code never inherits parent credentials.
    codewhale_runtime::child_env::apply_to_tokio_command(
        &mut cmd,
        codewhale_runtime::child_env::string_map_env(&exec_env.env),
    );
    Ok(SandboxedCommand {
        command: cmd,
        sandbox: exec_env.scratch.take(),
    })
}
