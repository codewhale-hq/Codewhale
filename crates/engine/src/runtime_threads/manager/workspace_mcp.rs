use super::*;
use codewhale_runtime::credentials::context::McpAccountConnector;

mod account;
use crate::mcp::account_connector::SERVER;
use account::WorkspaceConnector;

struct WorkspaceMcpBearer {
    url: String,
    env: String,
    token: String,
    generation: u64,
}

pub(super) struct WorkspaceMcpAuth {
    account: WorkspaceConnector,
    base: Arc<dyn codewhale_runtime::credentials::AuthContext>,
    bearers: parking_lot::RwLock<HashMap<String, WorkspaceMcpBearer>>,
}

impl codewhale_runtime::credentials::AuthContext for WorkspaceMcpAuth {
    fn env(&self, name: &str) -> Option<String> {
        self.base.env(name)
    }

    fn mcp_account_connector(&self) -> Option<&dyn McpAccountConnector> {
        Some(&self.account)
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
            .lock()
            .entry(workspace.to_path_buf())
            .or_insert_with(|| {
                Arc::new(WorkspaceMcpAuth {
                    account: WorkspaceConnector::new(workspace, self),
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

    pub(super) fn clear_all_workspace_mcp_bearers(&self) {
        for context in self.workspace_mcp_auth.lock().values() {
            context.account.clear();
            context.bearers.write().clear();
        }
    }

    pub fn clear_global_mcp_bearers(&self, server: &str) {
        for context in self.workspace_mcp_auth.lock().values() {
            if server == SERVER {
                context.account.clear();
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
            if let Some(context) = self.workspace_mcp_auth.lock().get(workspace) {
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
        static NEXT_GRANT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);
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

    pub fn mcp_auth_context(&self) -> Arc<dyn codewhale_runtime::credentials::AuthContext> {
        Arc::clone(&self.manager_cfg.mcp_auth_context.0)
    }
}
