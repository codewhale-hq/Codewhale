use super::*;
use crate::mcp::project_authority::{CONNECTOR_RECEIPT, connector_digest, opted_in};
use crate::mcp::{
    SharedRuntimeMcpServers, account_connector::validate_definition, load_config,
    project_authority::approved_project_mcp,
};
use codewhale_account_cli::{
    AccountClient,
    device_connector::{ACCOUNT_CONNECTOR_URL, ConnectorAccess, ConnectorOwner},
};
use codewhale_mcp::config::McpConfig;
use codewhale_runtime::config::project_receipt_for_workspace;
use parking_lot::RwLock;
use reqwest::header::HeaderValue;
use std::sync::atomic::{AtomicU64, Ordering};

#[derive(PartialEq, Eq)]
struct Approval {
    digest: String,
    receipt: String,
    profile: Option<String>,
    definition: Value,
}

struct Binding {
    approval: Approval,
    owner: ConnectorOwner,
    generation: u64,
    proof: RwLock<Option<Arc<ConnectorAccess>>>,
}

#[derive(Default)]
struct Slot {
    revision: u64,
    binding: Option<Arc<Binding>>,
    revoked: Option<String>,
}

impl Slot {
    fn clear(&mut self) {
        self.revision = self.revision.wrapping_add(1);
        if let Some(binding) = self.binding.take() {
            self.revoked = Some(binding.approval.receipt.clone());
        }
    }
}

pub(super) struct WorkspaceConnector {
    workspace: PathBuf,
    config: std::sync::Weak<RwLock<Config>>,
    dynamic: SharedRuntimeMcpServers,
    slot: RwLock<Slot>,
}

impl WorkspaceConnector {
    pub(super) fn new(workspace: &Path, manager: &RuntimeThreadManager) -> Self {
        Self {
            workspace: workspace.to_owned(),
            config: Arc::downgrade(&manager.config),
            dynamic: manager.mcp_runtime_servers(workspace),
            slot: RwLock::default(),
        }
    }

    pub(super) fn clear(&self) {
        self.slot.write().clear();
    }

    fn selection(&self) -> Option<(Option<String>, PathBuf)> {
        if !opted_in() || self.dynamic.read().contains_key(SERVER) {
            return None;
        }
        let config = self.config.upgrade()?;
        let config = config.read();
        if config.runtime_chat_isolated || config.session_provider_keys_only {
            return None;
        }
        Some((config.account_profile.clone(), config.mcp_config_path()))
    }

    fn approval(&self) -> Option<Approval> {
        let (profile, global) = self.selection()?;
        let reviewed = approved_project_mcp(&self.workspace).ok()?;
        if reviewed.workspace != self.workspace
            || load_config(&global).ok()?.servers.contains_key(SERVER)
        {
            return None;
        }
        let project: McpConfig = serde_json::from_str(&reviewed.contents).ok()?;
        let server = project.servers.get(SERVER)?;
        validate_definition(SERVER, server).ok()?;
        Some(Approval {
            profile,
            digest: reviewed.digest,
            receipt: project_receipt_for_workspace(&self.workspace, CONNECTOR_RECEIPT)?,
            definition: serde_json::to_value(server).ok()?,
        })
    }

    fn active(&self, generation: u64) -> Option<Arc<Binding>> {
        self.slot
            .read()
            .binding
            .as_ref()
            .filter(|binding| binding.generation == generation)
            .cloned()
    }

    fn client(&self, binding: &Binding) -> Option<AccountClient> {
        if self.approval()? != binding.approval {
            return None;
        }
        let client = AccountClient::new(binding.approval.profile.as_deref(), None).ok()?;
        if client.connector_owner().ok()?.as_ref() != Some(&binding.owner) {
            return None;
        }
        self.active(binding.generation)?;
        Some(client)
    }

    fn header(&self, generation: u64) -> Option<HeaderValue> {
        let binding = self.active(generation)?;
        let client = self.client(&binding)?;
        let cached = binding.proof.read().clone();
        let proof = match cached {
            Some(proof) if proof.expires_at() > Utc::now().timestamp() + 10 => proof,
            _ => {
                let proof = match client.connector_access(&binding.owner, ACCOUNT_CONNECTOR_URL) {
                    Ok(proof) => Arc::new(proof),
                    Err(error) => {
                        if error.is::<codewhale_account_cli::device_connector::ConnectorDenied>() {
                            self.revoke(generation);
                        }
                        return None;
                    }
                };
                self.active(generation)?;
                *binding.proof.write() = Some(Arc::clone(&proof));
                proof
            }
        };
        if self.approval()? != binding.approval {
            return None;
        }
        let token = proof.bearer(&client, ACCOUNT_CONNECTOR_URL).ok()?;
        let mut value = HeaderValue::from_str(&format!("Bearer {token}")).ok()?;
        value.set_sensitive(true);
        self.active(generation)?;
        Some(value)
    }
}

impl McpAccountConnector for WorkspaceConnector {
    fn bind(&self, definition: &Value) -> Option<u64> {
        let revision = self.slot.read().revision;
        let approval = self.approval()?;
        if approval.definition != *definition {
            return None;
        }
        let owner = AccountClient::new(approval.profile.as_deref(), None)
            .ok()?
            .connector_owner()
            .ok()??;
        let (nonce, stored) = approval.receipt.split_once(':')?;
        if uuid::Uuid::parse_str(nonce).is_err()
            || stored
                != connector_digest(
                    &self.workspace,
                    &approval.digest,
                    &owner.approval_id(),
                    nonce,
                )
            || self.approval()? != approval
        {
            return None;
        }
        let mut slot = self.slot.write();
        if let Some(binding) = &slot.binding
            && binding.approval == approval
            && binding.owner == owner
        {
            return Some(binding.generation);
        }
        if revision != slot.revision || slot.revoked.as_ref() == Some(&approval.receipt) {
            return None;
        }
        static NEXT: AtomicU64 = AtomicU64::new(1 << 63);
        let generation = NEXT.fetch_add(1, Ordering::Relaxed);
        slot.clear();
        slot.binding = Some(Arc::new(Binding {
            approval,
            owner,
            generation,
            proof: RwLock::default(),
        }));
        Some(generation)
    }

    fn generation(&self) -> Option<u64> {
        self.slot
            .read()
            .binding
            .as_ref()
            .map(|binding| binding.generation)
    }

    fn authorization(&self, generation: u64, target: &str) -> Option<HeaderValue> {
        if target != ACCOUNT_CONNECTOR_URL {
            return None;
        }
        let header = self.header(generation);
        if header.is_none() {
            self.current(generation);
        }
        header
    }

    fn current(&self, generation: u64) -> bool {
        if self
            .active(generation)
            .and_then(|binding| self.client(&binding))
            .is_none()
        {
            self.revoke(generation);
            return false;
        }
        true
    }

    fn revoke(&self, generation: u64) {
        let mut slot = self.slot.write();
        if slot
            .binding
            .as_ref()
            .is_some_and(|binding| binding.generation == generation)
        {
            slot.clear();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::mcp::project_authority::{
        approve_project_mcp_for_profile, review_project_mcp, revoke_project_mcp,
    };
    use crate::test_support::{EnvVarGuard, lock_test_env};
    use codewhale_secrets::account::{
        AccountAuthBundle, AccountDeviceAccess, AccountEnrollmentReceipt, AccountSession,
        AccountSessionStore, AccountUser, DEFAULT_ACCOUNT_API_BASE, secure_account_session_secrets,
    };

    fn enroll(profile: Option<&str>, user: &str) -> Result<()> {
        let store = AccountSessionStore::new(
            secure_account_session_secrets()?,
            profile,
            DEFAULT_ACCOUNT_API_BASE,
        );
        let device = store.device_id()?;
        let now = Utc::now();
        let key = "0123456789abcdef01234567";
        store.with_transaction(|tx| {
            tx.replace(AccountAuthBundle {
                token_type: "Bearer".into(),
                access_token: "synthetic-access".into(),
                refresh_token: "synthetic-refresh".into(),
                user: Some(AccountUser {
                    id: user.into(),
                    ..Default::default()
                }),
                session: Some(AccountSession {
                    id: "synthetic-session".into(),
                    expires_at: (now + chrono::Duration::minutes(15)).to_rfc3339(),
                    refresh_expires_at: (now + chrono::Duration::days(1)).to_rfc3339(),
                    ..Default::default()
                }),
            })?;
            tx.set_device_access(AccountDeviceAccess {
                enrollment_id: Some("00a79651-be2a-4b03-ac72-869859ff9b67".into()),
                enrollment_receipt: Some(AccountEnrollmentReceipt {
                    approved_at: now.timestamp() - 60,
                    replaced_key_ids: vec![],
                    replaced_enrollment_ids: vec![],
                    replaced_runner_id: None,
                }),
                device_id: device,
                account_id: user.into(),
                session_id: "synthetic-session".into(),
                api_key_id: key.into(),
                credential: format!("cwc_key_{key}_{}", "A".repeat(43)),
                expires_at: now.timestamp() + 120,
            })
        })?;
        Ok(())
    }

    #[test]
    fn account_connector_requires_approval_for_this_workspace_profile_and_enrollment_after_restart()
    -> Result<()> {
        codewhale_release::tls::ensure_rustls_crypto_provider();
        let _env = lock_test_env();
        let temp = tempfile::tempdir()?;
        let root = temp.path().canonicalize()?;
        let workspace = root.join("project");
        let project_file = workspace.join(".codewhale/mcp.json");
        let config_file = root.join("config.toml");
        let global = root.join("global-mcp.json");
        let _home = EnvVarGuard::set("CODEWHALE_HOME", &root);
        let _config = EnvVarGuard::set("CODEWHALE_CONFIG_PATH", &config_file);
        let _api = EnvVarGuard::remove("CODEWHALE_API_BASE");
        let _cloud = EnvVarGuard::set("CODEWHALE_CLOUD_API_BASE", DEFAULT_ACCOUNT_API_BASE);
        let _disabled = EnvVarGuard::remove("CODEWHALE_DEVICE_ENROLLMENT");
        fs::create_dir_all(project_file.parent().unwrap())?;
        let bytes =
            serde_json::to_vec(&json!({"servers":{(SERVER):{"url":ACCOUNT_CONNECTOR_URL}}}))?;
        fs::write(&project_file, &bytes)?;
        let server = serde_json::from_slice::<McpConfig>(&bytes)?.servers[SERVER].clone();
        let definition = serde_json::to_value(&server)?;
        let config = Arc::new(RwLock::new(Config::default()));
        config.write().account_profile = Some("selected".into());
        config.write().mcp_config_path = Some(global.to_string_lossy().into_owned());
        let start = || WorkspaceConnector {
            workspace: workspace.clone(),
            config: Arc::downgrade(&config),
            dynamic: Default::default(),
            slot: Default::default(),
        };
        enroll(None, "default-owner")?;
        enroll(Some("selected"), "selected-owner")?;
        let digest = review_project_mcp(&workspace)
            .map_err(anyhow::Error::msg)?
            .digest;
        let runtime = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()?;
        let approve = || {
            runtime.block_on(approve_project_mcp_for_profile(
                &workspace,
                &digest,
                Some("selected"),
            ))
        };
        codewhale_runtime::config::save_workspace_trust(&workspace)?;
        assert!(approve().is_err());
        let _enabled = EnvVarGuard::set("CODEWHALE_DEVICE_ENROLLMENT", "1");
        let workspace_auth = start();
        assert!(workspace_auth.bind(&definition).is_none());
        approve().map_err(anyhow::Error::msg)?;
        assert_eq!(fs::read(&project_file)?, bytes);
        let receipt = fs::read_to_string(&config_file)?;
        for private in [
            "cwc_key_",
            "synthetic-",
            "selected-owner",
            "default-owner",
            "00a79651",
        ] {
            assert!(!receipt.contains(private));
        }
        let generation = workspace_auth
            .bind(&definition)
            .context("missing selected approval")?;
        assert_eq!(workspace_auth.bind(&definition), Some(generation));
        assert!(workspace_auth.current(generation));
        assert!(start().bind(&definition).is_some());
        config.write().account_profile = None;
        assert!(start().bind(&definition).is_none());
        assert!(!workspace_auth.current(generation));
        config.write().account_profile = Some("selected".into());
        assert!(workspace_auth.bind(&definition).is_none());
        approve().map_err(anyhow::Error::msg)?;
        let renewed = workspace_auth
            .bind(&definition)
            .context("missing replacement approval")?;
        assert_ne!(generation, renewed);
        workspace_auth.revoke(generation);
        assert!(workspace_auth.current(renewed));
        workspace_auth.dynamic.write().insert(SERVER.into(), server);
        assert!(!workspace_auth.current(renewed));
        fs::write(&global, &bytes)?;
        assert!(start().bind(&definition).is_none());
        fs::write(&global, b"{}")?;
        enroll(Some("selected"), "replacement-owner")?;
        assert!(start().bind(&definition).is_none());
        approve().map_err(anyhow::Error::msg)?;
        let restarted = start();
        let active = restarted
            .bind(&definition)
            .context("missing new account consent")?;
        fs::write(&project_file, [bytes.as_slice(), b"\n"].concat())?;
        assert!(!restarted.current(active));
        fs::write(&project_file, &bytes)?;
        revoke_project_mcp(&workspace).map_err(anyhow::Error::msg)?;
        assert!(start().bind(&definition).is_none());
        Ok(())
    }
}
