use super::account_connector::{SERVER, validate_definition};
use crate::hooks::authority::{
    MCP_FILE, ReviewedProjectFile, approve_project_file, approved_project_file, review_project_file,
};
use codewhale_account_cli::{
    connectors::{AccountConnectors, ConnectorSource},
    device_connector::ACCOUNT_CONNECTOR_URL,
};
use sha2::{Digest, Sha256};
use std::path::Path;

pub(crate) const CONNECTOR_RECEIPT: &str = "mcp_account_sha256";

pub(crate) fn connector_digest(
    workspace: &Path,
    digest: &str,
    owner_id: &str,
    nonce: &str,
) -> String {
    let mut hash = Sha256::new();
    hash.update(b"codewhale-workspace-account-connector-v1\0");
    hash.update(workspace.as_os_str().as_encoded_bytes());
    hash.update([0]);
    hash.update(digest.as_bytes());
    hash.update(owner_id.as_bytes());
    hash.update(nonce.as_bytes());
    codewhale_runtime::hashing::hex_bytes(hash.finalize())
}

pub(crate) fn opted_in() -> bool {
    std::env::var_os("CODEWHALE_DEVICE_ENROLLMENT").as_deref() == Some(std::ffi::OsStr::new("1"))
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ProjectMcpStatus {
    Absent,
    Untrusted,
    Unreadable(String),
    Unapproved { digest: String },
    Approved { digest: String },
}

pub fn review_project_mcp(workspace: &Path) -> Result<ReviewedProjectFile, String> {
    review_project_file(workspace, MCP_FILE)
}

pub fn approved_project_mcp(workspace: &Path) -> Result<ReviewedProjectFile, String> {
    approved_project_file(workspace, MCP_FILE)
}

pub fn approve_project_mcp(workspace: &Path, reviewed_digest: &str) -> Result<(), String> {
    approve_with_profile(workspace, reviewed_digest, None)
}

pub async fn approve_project_mcp_for_profile(
    workspace: &Path,
    reviewed_digest: &str,
    profile: Option<&str>,
) -> Result<(), String> {
    let workspace = workspace.to_owned();
    let digest = reviewed_digest.to_owned();
    let profile = profile.map(str::to_owned);
    codewhale_runtime::runtime_control::owner_work(move || {
        Ok(approve_with_profile(
            &workspace,
            &digest,
            profile.as_deref(),
        ))
    })
    .await
    .map_err(|_| "Could not approve project MCP servers.".to_owned())?
}

fn approve_with_profile(
    workspace: &Path,
    reviewed_digest: &str,
    profile: Option<&str>,
) -> Result<(), String> {
    approve_project_file(workspace, MCP_FILE, reviewed_digest, |reviewed| {
        let workspace =
            super::checked_workspace_path(workspace).map_err(|error| error.to_string())?;
        if workspace != reviewed.workspace {
            return Err("Workspace changed during approval.".into());
        }
        let config: codewhale_mcp::config::McpConfig = serde_json::from_str(&reviewed.contents)
            .map_err(|_| "Invalid MCP JSON; correct it before approval".to_string())?;
        for server in config.servers.values() {
            if server.command.is_some() && server.url.is_none() {
                super::resolve_project_mcp_cwd(&workspace, server.cwd.as_deref())
                    .map_err(|error| error.to_string())?;
            }
        }
        let Some(server) = config.servers.get(SERVER) else {
            return Ok(None);
        };
        validate_account_entry(server)?;
        if !opted_in() {
            return Err("Enable device enrollment before approving the account connector.".into());
        }
        let Some(ConnectorSource::Device(owner)) = AccountConnectors::open(profile, None)
            .and_then(|accounts| accounts.source())
            .ok()
            .flatten()
        else {
            return Err(
                "Sign in on an enrolled device before approving the account connector.".to_owned(),
            );
        };
        let nonce = uuid::Uuid::new_v4().to_string();
        let hash = connector_digest(
            &reviewed.workspace,
            &reviewed.digest,
            &owner.approval_id(),
            &nonce,
        );
        Ok(Some((CONNECTOR_RECEIPT, format!("{nonce}:{hash}"))))
    })
}

fn validate_account_entry(server: &codewhale_mcp::config::McpServerConfig) -> Result<(), String> {
    validate_definition(SERVER, server).map_err(|error| error.to_string())?;
    if server.url.as_deref() != Some(ACCOUNT_CONNECTOR_URL) {
        return Err("The project account connector must use the enrolled device address.".into());
    }
    Ok(())
}

pub(super) fn device_receipt(
    workspace: &Path,
    global: &Path,
    owner: &str,
) -> Option<(String, Vec<String>, Vec<String>)> {
    if !opted_in()
        || super::load_config(global)
            .ok()?
            .servers
            .contains_key(SERVER)
    {
        return None;
    }
    let project = approved_project_mcp(workspace).ok()?;
    if project.workspace != workspace {
        return None;
    }
    let config: codewhale_mcp::config::McpConfig = serde_json::from_str(&project.contents).ok()?;
    let server = config.servers.get(SERVER)?;
    validate_account_entry(server).ok()?;
    let receipt =
        codewhale_runtime::config::project_receipt_for_workspace(workspace, CONNECTOR_RECEIPT)?;
    let (nonce, saved) = receipt.split_once(':')?;
    uuid::Uuid::parse_str(nonce).ok()?;
    (saved == connector_digest(workspace, &project.digest, owner, nonce)).then(|| {
        (
            receipt,
            server.enabled_tools.clone(),
            server.disabled_tools.clone(),
        )
    })
}

pub fn revoke_project_mcp(workspace: &Path) -> Result<(), String> {
    codewhale_runtime::config::save_workspace_project_receipts(
        workspace,
        &[
            (codewhale_runtime::config::MCP_RECEIPT_KEY, ""),
            (CONNECTOR_RECEIPT, ""),
        ],
    )
    .map(|_| ())
    .map_err(|_| "Could not revoke project MCP approval".to_string())
}

#[must_use]
pub fn project_mcp_status(workspace: &Path) -> ProjectMcpStatus {
    let Ok(workspace) = super::checked_workspace_path(workspace) else {
        return ProjectMcpStatus::Absent;
    };
    let path = workspace.join(".codewhale").join("mcp.json");
    if path
        .symlink_metadata()
        .is_err_and(|e| e.kind() == std::io::ErrorKind::NotFound)
    {
        return ProjectMcpStatus::Absent;
    }
    if !codewhale_runtime::config::is_workspace_trusted(&workspace) {
        return ProjectMcpStatus::Untrusted;
    }
    match review_project_mcp(&workspace) {
        Err(error) => ProjectMcpStatus::Unreadable(error),
        Ok(reviewed) => {
            let approved = codewhale_runtime::config::project_receipt_for_workspace(
                &reviewed.workspace,
                codewhale_runtime::config::MCP_RECEIPT_KEY,
            )
            .as_deref()
                == Some(&reviewed.digest);
            if approved {
                ProjectMcpStatus::Approved {
                    digest: reviewed.digest,
                }
            } else {
                ProjectMcpStatus::Unapproved {
                    digest: reviewed.digest,
                }
            }
        }
    }
}

pub(super) fn carry_approval_across_product_edit(
    path: &Path,
    original: Option<&str>,
    written: &str,
) -> anyhow::Result<()> {
    let Some(original) = original else {
        return Ok(());
    };
    if path.file_name() != Some(std::ffi::OsStr::new("mcp.json")) {
        return Ok(());
    }
    let Some(dir) = path.parent() else {
        return Ok(());
    };
    if dir.file_name() != Some(std::ffi::OsStr::new(".codewhale")) {
        return Ok(());
    }
    let Some(workspace) = dir.parent().map(super::normalize_workspace_path) else {
        return Ok(());
    };
    let digest = |text: &str| -> String {
        Sha256::digest(text.as_bytes())
            .iter()
            .map(|byte| format!("{byte:02x}"))
            .collect()
    };
    let receipt = codewhale_runtime::config::project_receipt_for_workspace(
        &workspace,
        codewhale_runtime::config::MCP_RECEIPT_KEY,
    );
    if receipt.as_deref() != Some(digest(original).as_str())
        || !codewhale_runtime::config::is_workspace_trusted(&workspace)
    {
        return Ok(());
    }
    codewhale_runtime::config::save_workspace_project_receipt(
        &workspace,
        codewhale_runtime::config::MCP_RECEIPT_KEY,
        &digest(written),
    )
    .map_err(|_| {
        anyhow::anyhow!(
            "MCP config saved, but its project approval could not be updated; run /mcp review and /mcp approve again"
        )
    })?;
    Ok(())
}
