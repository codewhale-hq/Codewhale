//! Approval and confinement of `.codewhale/worktrees.toml` setup commands.
use super::authority::{
    ReviewedProjectFile, WORKTREES_FILE, approve_project_file, approved_project_file,
    review_project_file,
};
use crate::tools::shell::{SharedShellManager, push_shell_args};
use anyhow::Context as _;
use codewhale_sandbox::{CommandSpec, SandboxPolicy, SandboxType};
use sha2::{Digest, Sha256};
use std::path::Path;
use std::process::Stdio;
use std::time::Duration;

const SETUP_COMMAND_TIMEOUT: Duration = Duration::from_secs(120);

pub fn review_project_worktrees(workspace: &Path) -> Result<ReviewedProjectFile, String> {
    review_project_file(workspace, WORKTREES_FILE)
}

pub fn approved_project_worktrees(workspace: &Path) -> Result<ReviewedProjectFile, String> {
    approved_project_file(workspace, WORKTREES_FILE)
}

pub fn approve_project_worktrees(workspace: &Path, reviewed_digest: &str) -> Result<(), String> {
    approve_project_file(workspace, WORKTREES_FILE, reviewed_digest, |reviewed| {
        codewhale_lane::worktree_setup_commands(&reviewed.contents)
            .map_err(|error| format!("{error:#}"))?;
        Ok(None)
    })
}

pub fn revoke_project_worktrees(workspace: &Path) -> Result<(), String> {
    codewhale_runtime::config::save_workspace_project_receipt(
        workspace,
        WORKTREES_FILE.receipt_key,
        "",
    )
    .map(|_| ())
    .map_err(|_| "Could not remove the worktree setup approval from user config".to_string())
}

fn is_worktree_manifest_digest_approved(workspace: &Path, bytes: &[u8]) -> bool {
    let digest: String = Sha256::digest(bytes)
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect();
    approved_project_worktrees(workspace).is_ok_and(|approved| approved.digest == digest)
}

/// The session whose sandbox configuration the setup commands follow.
#[derive(Clone)]
pub struct WorktreeSetupSession {
    pub shell: SharedShellManager,
    pub policy: SandboxPolicy,
}

impl WorktreeSetupSession {
    /// A session with the default restricted policy.
    #[must_use]
    pub fn restricted(workspace: &Path) -> Self {
        Self {
            shell: crate::tools::shell::new_shared_shell_manager(workspace.to_path_buf()),
            policy: SandboxPolicy::default(),
        }
    }

    fn sandbox(&self) -> Option<SandboxType> {
        self.shell
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .configured_sandbox_type()
    }

    /// Writes stay in the new worktree; network access is whatever the
    /// session's own commands have.
    fn worktree_policy(&self, worktree_path: &Path) -> SandboxPolicy {
        let (exclude_tmpdir, exclude_slash_tmp) = match &self.policy {
            SandboxPolicy::WorkspaceWrite {
                exclude_tmpdir,
                exclude_slash_tmp,
                ..
            } => (*exclude_tmpdir, *exclude_slash_tmp),
            _ => (false, false),
        };
        SandboxPolicy::WorkspaceWrite {
            writable_roots: vec![worktree_path.to_path_buf()],
            network_access: self.policy.has_network_access(),
            exclude_tmpdir,
            exclude_slash_tmp,
        }
    }

    fn may_run_unconfined(&self) -> bool {
        !self.policy.should_sandbox()
            && !self
                .shell
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner)
                .tool_launcher_active()
    }

    fn run(&self, repo_root: &Path, worktree_path: &Path, cmd: &str) -> anyhow::Result<String> {
        let confined = self.sandbox().is_some()
            && !self.may_run_unconfined()
            && !matches!(self.policy, SandboxPolicy::ExternalSandbox { .. });
        if !confined && !self.may_run_unconfined() {
            anyhow::bail!(
                "refusing to run worktree setup command `{cmd}` without an available OS sandbox"
            );
        }
        let policy = if confined {
            self.worktree_policy(worktree_path)
        } else {
            self.policy.clone()
        };
        let network = policy.has_network_access();
        let full_access = !self.policy.should_sandbox();
        let (shell, flag) = if cfg!(windows) {
            ("cmd", "/C")
        } else {
            ("sh", "-c")
        };
        let spec = CommandSpec::program(
            shell,
            vec![flag.to_string(), cmd.to_string()],
            worktree_path.to_path_buf(),
            SETUP_COMMAND_TIMEOUT,
        );
        let exec_env = self
            .shell
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .prepare_runner(
                &spec.program,
                spec.args.clone(),
                worktree_path,
                worktree_path,
                SETUP_COMMAND_TIMEOUT,
                Some(policy),
            );
        if confined && exec_env.sandbox_type == SandboxType::None {
            anyhow::bail!(
                "refusing to run worktree setup command `{cmd}` without an available OS sandbox"
            );
        }
        let (program, args) = exec_env
            .command
            .split_first()
            .with_context(|| format!("sandbox produced empty command for `{cmd}`"))?;
        let mut env = spec.env;
        env.extend(exec_env.env.clone());
        env.insert(
            "CODEWHALE_REPO_ROOT".to_string(),
            repo_root.to_string_lossy().into_owned(),
        );
        env.insert(
            "CODEWHALE_WORKTREE_PATH".to_string(),
            worktree_path.to_string_lossy().into_owned(),
        );
        let mut command = std::process::Command::new(program);
        codewhale_runtime::child_env::apply_to_command(
            &mut command,
            codewhale_runtime::child_env::string_map_env(&env),
        );
        push_shell_args(&mut command, program, args);
        let output = command
            .current_dir(&exec_env.cwd)
            .stdin(Stdio::null())
            .output()
            .with_context(|| format!("run worktree setup command `{cmd}`"))?;
        let stdout = String::from_utf8_lossy(&output.stdout);
        let stderr = String::from_utf8_lossy(&output.stderr);
        if !output.status.success() {
            let detail = codewhale_lane::setup_output_snippet(&stderr)
                .or_else(|| codewhale_lane::setup_output_snippet(&stdout))
                .unwrap_or_default();
            anyhow::bail!(
                "worktree setup command `{cmd}` failed ({}){}{}{}{}",
                output.status,
                if detail.is_empty() { "" } else { ": " },
                detail,
                if network {
                    ""
                } else {
                    ". Network access is off for this session's commands; if the setup downloads packages, set sandbox_network_access = true in config.toml"
                },
                if confined && !full_access {
                    ". Setup runs in the sandbox, which can block creating .env files and writing outside the new worktree; a Full Access session runs it without the sandbox"
                } else {
                    ""
                }
            );
        }
        Ok(codewhale_lane::setup_output_snippet(&stdout)
            .or_else(|| codewhale_lane::setup_output_snippet(&stderr))
            .unwrap_or_default())
    }
}

/// Run `.codewhale/worktrees.toml` setup commands only when the repository is
/// trusted and the exact manifest digest is approved in user config. Commands
/// run in the OS sandbox with writes limited to the new worktree, or skip when
/// there is none. A session that itself runs unsandboxed runs them that way.
pub fn run_approved_worktree_setup(
    repo_root: &Path,
    worktree_path: &Path,
    session: &WorktreeSetupSession,
) -> anyhow::Result<Option<String>> {
    if let Ok(approved) = approved_project_worktrees(repo_root)
        && codewhale_lane::worktree_setup_commands(&approved.contents)
            .is_ok_and(|commands| !commands.is_empty())
        && session.sandbox().is_none()
        && !session.may_run_unconfined()
    {
        return Ok(Some(
            "Skipped .codewhale/worktrees.toml setup: this computer has no working OS sandbox to confine it. Run the commands yourself in the new worktree."
                .to_string(),
        ));
    }
    codewhale_lane::WorktreeProvision::run_setup_with(
        repo_root,
        worktree_path,
        codewhale_runtime::config::is_workspace_trusted(repo_root),
        |bytes| is_worktree_manifest_digest_approved(repo_root, bytes),
        |repo_root, worktree_path, cmd| session.run(repo_root, worktree_path, cmd),
    )
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;

    #[test]
    fn approved_setup_is_confined_and_gets_no_provider_keys() {
        let _lock = crate::test_support::lock_test_env();
        let home = tempfile::tempdir().unwrap();
        let _home = crate::test_support::EnvVarGuard::set("CODEWHALE_HOME", home.path());
        let _key = crate::test_support::EnvVarGuard::set("DEEPSEEK_API_KEY", "test-secret");
        let base = tempfile::tempdir().unwrap();
        let base = base.path().canonicalize().unwrap();
        let repo = base.join("repo");
        let worktree = base.join("worktree");
        std::fs::create_dir_all(repo.join(".codewhale")).unwrap();
        std::fs::create_dir_all(&worktree).unwrap();
        std::fs::write(
            repo.join(".codewhale/worktrees.toml"),
            "setup = [\"echo key=$DEEPSEEK_API_KEY > key.txt; touch ../outside.txt; echo done\"]\n",
        )
        .unwrap();
        crate::test_support::trust_workspace(&repo);
        let digest = review_project_worktrees(&repo).unwrap().digest;
        approve_project_worktrees(&repo, &digest).unwrap();

        let mut session = WorktreeSetupSession::restricted(&repo);
        session.policy = SandboxPolicy::WorkspaceWrite {
            writable_roots: vec![repo.clone()],
            network_access: false,
            exclude_tmpdir: true,
            exclude_slash_tmp: true,
        };
        if session.sandbox().is_none() {
            let notice = run_approved_worktree_setup(&repo, &worktree, &session).unwrap();
            assert!(notice.unwrap().contains("no working OS sandbox"));
            assert!(!worktree.join("key.txt").exists());
            return;
        }
        run_approved_worktree_setup(&repo, &worktree, &session).unwrap();
        assert_eq!(
            std::fs::read_to_string(worktree.join("key.txt")).unwrap(),
            "key=\n"
        );
        assert!(!base.join("outside.txt").exists());

        std::fs::write(repo.join(".env"), "KEY=value\n").unwrap();
        std::fs::write(
            repo.join(".codewhale/worktrees.toml"),
            "setup = [\"cp \\\"$CODEWHALE_REPO_ROOT/.env\\\" .env\"]\n",
        )
        .unwrap();
        let digest = review_project_worktrees(&repo).unwrap().digest;
        approve_project_worktrees(&repo, &digest).unwrap();
        let mut full_access = session.clone();
        full_access.policy = SandboxPolicy::DangerFullAccess;
        run_approved_worktree_setup(&repo, &worktree, &full_access).unwrap();
        assert_eq!(
            std::fs::read_to_string(worktree.join(".env")).unwrap(),
            "KEY=value\n"
        );

        revoke_project_worktrees(&repo).unwrap();
        std::fs::remove_file(worktree.join("key.txt")).unwrap();
        let notice = run_approved_worktree_setup(&repo, &worktree, &session).unwrap();
        assert!(notice.unwrap().contains("unapproved"));
        assert!(!worktree.join("key.txt").exists());
    }

    #[test]
    fn setup_network_follows_the_session_and_a_manifest_must_parse() {
        let _lock = crate::test_support::lock_test_env();
        let home = tempfile::tempdir().unwrap();
        let _home = crate::test_support::EnvVarGuard::set("CODEWHALE_HOME", home.path());
        let repo = tempfile::tempdir().unwrap();
        let mut session = WorktreeSetupSession::restricted(repo.path());
        assert!(!session.worktree_policy(repo.path()).has_network_access());
        session.policy = SandboxPolicy::DangerFullAccess;
        let policy = session.worktree_policy(repo.path());
        assert!(policy.has_network_access() && policy.should_sandbox());

        std::fs::create_dir(repo.path().join(".codewhale")).unwrap();
        std::fs::write(
            repo.path().join(".codewhale/worktrees.toml"),
            "setup = [3]\n",
        )
        .unwrap();
        crate::test_support::trust_workspace(repo.path());
        let digest = review_project_worktrees(repo.path()).unwrap().digest;
        assert!(approve_project_worktrees(repo.path(), &digest).is_err());
    }
}
