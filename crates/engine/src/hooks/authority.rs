//! User-owned approval of the exact project hooks file, separate from folder trust.
use codewhale_config::ProjectHookAuthority;
use sha2::{Digest, Sha256};
use std::path::Path;

#[derive(Clone, Copy)]
pub(crate) struct ProjectFileKind {
    label: &'static str,
    file_name: &'static str,
    receipt_key: &'static str,
    review_hint: &'static str,
}

pub(crate) const HOOKS_FILE: ProjectFileKind = ProjectFileKind {
    label: "hooks",
    file_name: "hooks.toml",
    receipt_key: codewhale_runtime::config::HOOKS_RECEIPT_KEY,
    review_hint: "/hooks review, then /hooks approve <digest>",
};

pub(crate) const MCP_FILE: ProjectFileKind = ProjectFileKind {
    label: "MCP servers",
    file_name: "mcp.json",
    receipt_key: codewhale_runtime::config::MCP_RECEIPT_KEY,
    review_hint: "/mcp review, then /mcp approve <digest>",
};

pub(crate) const WORKTREES_FILE: ProjectFileKind = ProjectFileKind {
    label: "worktree setup",
    file_name: "worktrees.toml",
    receipt_key: codewhale_runtime::config::WORKTREES_RECEIPT_KEY,
    review_hint: "approve the .codewhale/worktrees.toml digest in user config",
};

pub struct ReviewedProjectFile {
    pub workspace: std::path::PathBuf,
    pub digest: String,
    pub contents: String,
}

/// Read once for both the digest and parsing. Repository symlinks and special
/// files are not executable configuration, even if the workspace is trusted.
pub(crate) fn review_project_file(
    workspace: &Path,
    kind: ProjectFileKind,
) -> Result<ReviewedProjectFile, String> {
    let label = kind.label;
    let workspace = workspace
        .canonicalize()
        .map_err(|_| format!("Cannot resolve {label} workspace"))?;
    let mut path = workspace.clone();
    for component in [".codewhale", kind.file_name] {
        path.push(component);
        let metadata = std::fs::symlink_metadata(&path)
            .map_err(|_| format!("Cannot read project {label} path"))?;
        if metadata.file_type().is_symlink() {
            return Err(format!("Project {label} path must not contain symlinks"));
        }
        if (component == ".codewhale" && !metadata.is_dir())
            || (component == kind.file_name && !metadata.is_file())
        {
            return Err(format!(
                "Project {label} must be a regular file in .codewhale"
            ));
        }
    }
    let contents = super::config::read_project_hooks_file(&path)
        .map_err(|_| format!("Cannot read project {label} file (maximum 1 MiB)"))?;
    let digest = Sha256::digest(contents.as_bytes())
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect();
    Ok(ReviewedProjectFile {
        workspace,
        digest,
        contents,
    })
}

pub(crate) fn approved_project_file(
    workspace: &Path,
    kind: ProjectFileKind,
) -> Result<ReviewedProjectFile, String> {
    let label = kind.label;
    if !codewhale_runtime::config::is_workspace_trusted(workspace) {
        return Err(format!(
            "Project {label} require workspace trust and separate approval"
        ));
    }
    let reviewed = review_project_file(workspace, kind)?;
    if codewhale_runtime::config::project_receipt_for_workspace(
        &reviewed.workspace,
        kind.receipt_key,
    )
    .as_deref()
        != Some(&reviewed.digest)
    {
        return Err(format!(
            "Project {label} are unapproved or changed; use {}",
            kind.review_hint
        ));
    }
    Ok(reviewed)
}

pub(crate) fn approve_project_file(
    workspace: &Path,
    kind: ProjectFileKind,
    reviewed_digest: &str,
    validate: impl FnOnce(&ReviewedProjectFile) -> Result<Option<(&'static str, String)>, String>,
) -> Result<(), String> {
    let label = kind.label;
    if !codewhale_runtime::config::is_workspace_trusted(workspace) {
        return Err(format!("Trust the workspace before approving its {label}"));
    }
    let reviewed = review_project_file(workspace, kind)?;
    if reviewed_digest != reviewed.digest {
        return Err(format!(
            "The {label} file does not match the reviewed digest; review it again"
        ));
    }
    let companion = validate(&reviewed)?;
    let mut receipts = vec![(kind.receipt_key, reviewed_digest)];
    if let Some((key, digest)) = companion.as_ref() {
        receipts.push((*key, digest.as_str()));
    }
    codewhale_runtime::config::save_workspace_project_receipts(&reviewed.workspace, &receipts)
        .map_err(|_| format!("Could not save {label} approval in user config"))?;
    Ok(())
}

pub fn review_project_hooks(workspace: &Path) -> Result<(ProjectHookAuthority, String), String> {
    let reviewed = review_project_file(workspace, HOOKS_FILE)?;
    Ok((
        ProjectHookAuthority {
            workspace: reviewed.workspace,
            digest: reviewed.digest,
        },
        reviewed.contents,
    ))
}

pub fn approved_project_hooks(workspace: &Path) -> Result<(ProjectHookAuthority, String), String> {
    let reviewed = approved_project_file(workspace, HOOKS_FILE)?;
    Ok((
        ProjectHookAuthority {
            workspace: reviewed.workspace,
            digest: reviewed.digest,
        },
        reviewed.contents,
    ))
}

pub fn verify_hook_authorities(
    plugin: Option<&codewhale_config::PluginAuthority>,
    project: Option<&ProjectHookAuthority>,
) -> Result<(), String> {
    if let Some(authority) = plugin {
        codewhale_plugins::registry::verify_plugin_component_authority(
            authority,
            codewhale_plugins::activation::PluginActivationCapability::Hooks,
        )?;
    }
    if let Some(authority) = project {
        let (current, _) = approved_project_hooks(&authority.workspace)?;
        if &current != authority {
            return Err("Project hooks changed after loading; review and approve again".into());
        }
    }
    Ok(())
}

pub fn approve_project_hooks(workspace: &Path, reviewed_digest: &str) -> Result<(), String> {
    approve_project_file(workspace, HOOKS_FILE, reviewed_digest, |reviewed| {
        let parsed = toml::from_str::<codewhale_config::hooks::HooksConfig>(&reviewed.contents)
            .map_err(|_| "Invalid hooks TOML")?;
        if parsed.validate().iter().any(|problem| problem.rejected) {
            return Err("Hooks contain invalid entries; correct them before approval".into());
        }
        Ok(None)
    })
}

pub fn review_project_worktrees(workspace: &Path) -> Result<ReviewedProjectFile, String> {
    review_project_file(workspace, WORKTREES_FILE)
}

pub fn approved_project_worktrees(workspace: &Path) -> Result<ReviewedProjectFile, String> {
    approved_project_file(workspace, WORKTREES_FILE)
}

pub fn approve_project_worktrees(workspace: &Path, reviewed_digest: &str) -> Result<(), String> {
    approve_project_file(workspace, WORKTREES_FILE, reviewed_digest, |_| Ok(None))
}

#[must_use]
pub fn is_worktree_manifest_digest_approved(workspace: &Path, bytes: &[u8]) -> bool {
    if !codewhale_runtime::config::is_workspace_trusted(workspace) {
        return false;
    }
    let Ok(canonical_workspace) = workspace.canonicalize() else {
        return false;
    };
    let digest: String = Sha256::digest(bytes)
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect();
    codewhale_runtime::config::project_receipt_for_workspace(
        &canonical_workspace,
        WORKTREES_FILE.receipt_key,
    )
    .as_deref()
        == Some(digest.as_str())
}

/// Run `.codewhale/worktrees.toml` setup commands only when the repository is
/// trusted, the exact manifest SHA-256 digest is approved in user config, and
/// an OS sandbox is available to confine execution to the new worktree with
/// network access disabled.
pub fn run_approved_worktree_setup(
    repo_root: &Path,
    worktree_path: &Path,
    trusted: bool,
) -> anyhow::Result<Option<String>> {
    codewhale_lane::WorktreeProvision::run_setup_with(
        repo_root,
        worktree_path,
        trusted,
        |bytes| is_worktree_manifest_digest_approved(repo_root, bytes),
        run_sandboxed_worktree_setup_command,
    )
}

fn run_sandboxed_worktree_setup_command(
    repo_root: &Path,
    worktree_path: &Path,
    cmd: &str,
) -> anyhow::Result<String> {
    use anyhow::Context as _;
    use codewhale_sandbox::{CommandSpec, SandboxManager, SandboxPolicy, SandboxType};

    let policy = SandboxPolicy::WorkspaceWrite {
        writable_roots: vec![worktree_path.to_path_buf()],
        network_access: false,
        exclude_tmpdir: false,
        exclude_slash_tmp: false,
    };
    let spec = CommandSpec::shell(
        cmd,
        worktree_path.to_path_buf(),
        std::time::Duration::from_secs(120),
    )
    .with_policy(policy)
    .with_env_var("CODEWHALE_REPO_ROOT", &repo_root.to_string_lossy())
    .with_env_var("CODEWHALE_WORKTREE_PATH", &worktree_path.to_string_lossy());
    let manager = SandboxManager::with_bwrap_preference(true);
    let exec_env = manager
        .try_prepare(&spec)
        .map_err(|reason| anyhow::anyhow!("refusing to run worktree setup command: {reason}"))?;
    if spec.sandbox_policy.should_sandbox() && exec_env.sandbox_type == SandboxType::None {
        anyhow::bail!(
            "refusing to run worktree setup command `{cmd}` without an available OS sandbox"
        );
    }
    let (program, args) = exec_env
        .command
        .split_first()
        .ok_or_else(|| anyhow::anyhow!("sandbox produced empty command for `{cmd}`"))?;
    let output = std::process::Command::new(program)
        .args(args)
        .current_dir(&exec_env.cwd)
        .envs(&exec_env.env)
        .output()
        .with_context(|| format!("run sandboxed worktree setup command `{cmd}`"))?;
    drop(exec_env);
    let stdout = String::from_utf8_lossy(&output.stdout);
    let stderr = String::from_utf8_lossy(&output.stderr);
    let snippet = |raw: &str| {
        let line = raw
            .lines()
            .map(str::trim)
            .find(|line| !line.is_empty())
            .unwrap_or("");
        let mut out = line.chars().take(120).collect::<String>();
        if line.chars().count() > 120 {
            out.push_str("...");
        }
        (!out.is_empty()).then_some(out)
    };
    if !output.status.success() {
        let detail = snippet(&stderr).or_else(|| snippet(&stdout)).unwrap_or_default();
        anyhow::bail!(
            "worktree setup command `{cmd}` failed ({}){}{}",
            output.status,
            if detail.is_empty() { "" } else { ": " },
            detail
        );
    }
    Ok(snippet(&stdout).or_else(|| snippet(&stderr)).unwrap_or_default())
}

/// The Native floor is sufficient for Native-authored shell contributions; it is not a legacy Hooks grant.
pub fn verify_hook(hook: &codewhale_config::hooks::Hook) -> Result<(), String> {
    if hook.native_shell.is_some() {
        let authority = hook
            .plugin_authority
            .as_ref()
            .ok_or("Native hook has no authority")?;
        codewhale_plugins::registry::verify_plugin_component_authority(
            authority,
            codewhale_plugins::activation::PluginActivationCapability::Native,
        )?;
        Ok(())
    } else {
        verify_hook_authorities(
            hook.plugin_authority.as_ref(),
            hook.project_authority.as_ref(),
        )
    }
}
