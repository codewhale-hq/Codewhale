use super::*;
use crate::mcp::account_connector::{AccountConnector, AccountGrants, SERVER};
use codewhale_runtime::credentials::context::McpAccountConnector;

static NEXT_GRANT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);

struct PluginGrant {
    lease: String,
    url: String,
    binding: String,
    token: String,
    generation: u64,
}

struct PluginGrants {
    owner: uuid::Uuid,
    account: Option<crate::profile_constitution::AccountEpoch>,
    grants: HashMap<String, PluginGrant>,
    issued: std::collections::HashSet<String>,
}

impl Default for PluginGrants {
    fn default() -> Self {
        Self {
            owner: uuid::Uuid::new_v4(),
            account: None,
            grants: HashMap::new(),
            issued: Default::default(),
        }
    }
}

impl PluginGrants {
    fn find(&self, server: &str, binding: &str) -> Option<&PluginGrant> {
        self.grants
            .get(server)
            .filter(|grant| grant.binding == binding)
    }
}

struct WorkspaceMcpBearer {
    url: String,
    env: String,
    token: String,
    generation: u64,
}

pub(super) struct WorkspaceMcpAuth {
    account: AccountConnector,
    workspace: PathBuf,
    plugins: parking_lot::Mutex<PluginGrants>,
    config: std::sync::Weak<parking_lot::RwLock<Config>>,
    base: Arc<dyn codewhale_runtime::credentials::AuthContext>,
    bearers: parking_lot::RwLock<HashMap<String, WorkspaceMcpBearer>>,
}

#[derive(Default)]
pub(super) struct WorkspaceMcpAuths {
    contexts: parking_lot::Mutex<HashMap<PathBuf, Arc<WorkspaceMcpAuth>>>,
    grants: AccountGrants,
}

impl WorkspaceMcpAuth {
    fn verified_plugins(&self) -> Option<parking_lot::MutexGuard<'_, PluginGrants>> {
        let config = self.config.upgrade()?;
        let config = config.read();
        let mut plugins = self.plugins.lock();
        let epoch = if config.runtime_chat_isolated || config.session_provider_keys_only {
            None
        } else {
            crate::profile_constitution::plugin_grant_epoch(config.account_profile.as_deref())
        };
        if epoch != plugins.account {
            *plugins = PluginGrants {
                account: epoch,
                ..Default::default()
            };
        }
        plugins.account.as_ref()?;
        Some(plugins)
    }
}

impl codewhale_runtime::credentials::AuthContext for WorkspaceMcpAuth {
    fn env(&self, name: &str) -> Option<String> {
        self.base.env(name)
    }

    fn mcp_account_connector(&self) -> Option<&dyn McpAccountConnector> {
        Some(&self.account)
    }

    fn plugin_mcp_owner(&self, workspace: &Path) -> Option<uuid::Uuid> {
        if workspace != self.workspace {
            return None;
        }
        Some(self.verified_plugins()?.owner)
    }

    fn plugin_mcp_lease(&self, server: &str, binding: &str) -> Option<String> {
        self.verified_plugins()?
            .find(server, binding)
            .map(|grant| grant.lease.clone())
    }

    fn plugin_mcp_generation(&self, server: &str, binding: &str) -> Option<u64> {
        self.verified_plugins()?
            .find(server, binding)
            .map(|grant| grant.generation)
    }

    fn reject_plugin_mcp_bearer(&self, server: &str, binding: &str, generation: u64) {
        let mut plugins = self.plugins.lock();
        if plugins
            .find(server, binding)
            .is_some_and(|grant| grant.generation == generation)
        {
            plugins.grants.remove(server);
        }
    }

    fn plugin_mcp_bearer(&self, server: &str, binding: &str) -> Option<(u64, String)> {
        self.verified_plugins()?
            .find(server, binding)
            .map(|grant| (grant.generation, grant.token.clone()))
    }

    fn mcp_bearer_generation(&self, server: &str, url: &str, env: &str) -> Option<u64> {
        self.bearers
            .read()
            .get(server)
            .filter(|entry| entry.url == url && entry.env == env)
            .map(|entry| entry.generation)
    }

    fn mcp_bearer(&self, server: &str, url: &str, env: &str) -> Option<(u64, String)> {
        self.bearers
            .read()
            .get(server)
            .filter(|entry| entry.url == url && entry.env == env)
            .map(|entry| (entry.generation, entry.token.clone()))
    }
}

impl RuntimeThreadManager {
    pub fn mcp_runtime_servers(&self, workspace: &Path) -> crate::mcp::SharedRuntimeMcpServers {
        self.runtime_mcp_servers
            .lock()
            .entry(workspace.to_path_buf())
            .or_default()
            .clone()
    }

    pub(super) fn workspace_mcp_auth(&self, workspace: &Path) -> Arc<WorkspaceMcpAuth> {
        self.workspace_mcp_auth
            .contexts
            .lock()
            .entry(workspace.to_path_buf())
            .or_insert_with(|| {
                Arc::new(WorkspaceMcpAuth {
                    account: AccountConnector::for_runtime(
                        &self.config,
                        self.workspace_mcp_auth.grants.clone(),
                        workspace,
                        self.mcp_runtime_servers(workspace),
                    ),
                    workspace: workspace.to_owned(),
                    plugins: Default::default(),
                    config: Arc::downgrade(&self.config),
                    base: self.mcp_auth_context(),
                    bearers: Default::default(),
                })
            })
            .clone()
    }

    pub fn workspace_mcp_auth_context(
        &self,
        workspace: &Path,
    ) -> Arc<dyn codewhale_runtime::credentials::AuthContext> {
        if self.host_profile.is_acp() || self.config.read().runtime_chat_isolated {
            return self.mcp_auth_context();
        }
        self.workspace_mcp_auth(workspace)
    }

    pub(super) fn refresh_mcp_grants(&self, old: &Config, next: &Config) {
        if next.runtime_chat_isolated {
            self.clear_all_workspace_mcp_bearers();
        } else if old.account_profile != next.account_profile || next.session_provider_keys_only {
            for context in self.workspace_mcp_auth.contexts.lock().values() {
                *context.plugins.lock() = PluginGrants::default();
            }
        }
    }

    pub fn clear_workspace_plugin_bearers(&self, workspace: &Path) {
        if let Some(context) = self.workspace_mcp_auth.contexts.lock().get(workspace) {
            *context.plugins.lock() = PluginGrants::default();
        }
    }

    pub fn revoke_workspace_plugin_bearer(
        &self,
        workspace: &Path,
        server: &str,
        url: &str,
        binding: &str,
        lease: &str,
    ) -> bool {
        let Some(context) = self
            .workspace_mcp_auth
            .contexts
            .lock()
            .get(workspace)
            .cloned()
        else {
            return false;
        };
        let mut plugins = context.plugins.lock();
        let Some(grant) = plugins.find(server, binding) else {
            return false;
        };
        if grant.url != url || grant.lease != lease {
            return false;
        }
        plugins.grants.remove(server);
        true
    }

    pub fn set_workspace_plugin_bearer(
        &self,
        workspace: &Path,
        server: &str,
        entry: &codewhale_mcp::config::McpServerConfig,
        binding: &str,
        lease: &str,
        token: String,
    ) -> bool {
        if self.host_profile.is_acp() {
            return false;
        }
        let Some(url) = entry.url.as_ref() else {
            return false;
        };
        let context = self.workspace_mcp_auth(workspace);
        let Some(review) = crate::mcp::plugin_bearer::review(context.as_ref(), server, entry)
        else {
            return false;
        };
        let Some(mut plugins) = context.verified_plugins() else {
            return false;
        };
        if review.owner != plugins.owner || review.binding != binding {
            return false;
        }
        if plugins.find(server, binding).is_some()
            || token.is_empty()
            || token.len() > 8192
            || !token.bytes().all(|b| b.is_ascii_graphic())
            || lease.len() != 64
            || !lease
                .bytes()
                .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
            || !plugins.issued.insert(lease.to_owned())
        {
            return false;
        }
        plugins.grants.insert(
            server.to_owned(),
            PluginGrant {
                lease: lease.to_owned(),
                url: url.clone(),
                binding: review.binding,
                token,
                generation: NEXT_GRANT.fetch_add(1, std::sync::atomic::Ordering::Relaxed),
            },
        );
        true
    }

    pub(super) fn clear_all_workspace_mcp_bearers(&self) {
        self.workspace_mcp_auth.grants.clear();
        for context in self.workspace_mcp_auth.contexts.lock().values() {
            context.account.clear();
            context.bearers.write().clear();
            *context.plugins.lock() = PluginGrants::default();
        }
    }

    pub fn clear_global_mcp_bearers(&self, server: &str) {
        for context in self.workspace_mcp_auth.contexts.lock().values() {
            if server == SERVER {
                context.account.pause();
            }
            context.bearers.write().remove(server);
        }
    }

    pub fn set_workspace_mcp_bearer(
        &self,
        workspace: &Path,
        server: &str,
        url: &str,
        env: &str,
        token: Option<String>,
    ) -> bool {
        let config = self.config.read();
        let allowed = !self.host_profile.is_acp() && !config.runtime_chat_isolated;
        let Some(token) = token else {
            if let Some(context) = self.workspace_mcp_auth.contexts.lock().get(workspace) {
                if server == SERVER {
                    context.account.clear();
                }
                context.bearers.write().remove(server);
            }
            return allowed;
        };
        if server == SERVER
            || !allowed
            || token.trim().is_empty()
            || token.chars().any(char::is_control)
        {
            return false;
        }
        self.workspace_mcp_auth(workspace).bearers.write().insert(
            server.to_owned(),
            WorkspaceMcpBearer {
                url: url.to_owned(),
                env: env.to_owned(),
                token,
                generation: NEXT_GRANT.fetch_add(1, std::sync::atomic::Ordering::Relaxed),
            },
        );
        true
    }

    pub fn account_grants(&self) -> &AccountGrants {
        &self.workspace_mcp_auth.grants
    }

    pub fn mcp_auth_context(&self) -> Arc<dyn codewhale_runtime::credentials::AuthContext> {
        Arc::clone(&self.manager_cfg.mcp_auth_context.0)
    }
}
