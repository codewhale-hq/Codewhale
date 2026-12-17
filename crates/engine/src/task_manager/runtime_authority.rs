use super::*;
use crate::mcp::{McpAuthContext, project_authority::opted_in};
use crate::tools::spec::RuntimeToolServices;

impl TaskManager {
    pub fn session_store_binding(&self) -> Option<crate::runtime_threads::RuntimeStoreBinding> {
        self.runtime_threads
            .as_ref()
            .map(|runtime| runtime.session_store_binding())
    }
}

impl RuntimeToolServices {
    pub fn tui_mcp_auth(&self, workspace: &Path, config: &Config) -> McpAuthContext {
        if !opted_in() || config.runtime_chat_isolated || config.session_provider_keys_only {
            return McpAuthContext::default();
        }
        let Some(runtime) = self
            .task_manager
            .as_ref()
            .and_then(|tasks| tasks.runtime_threads.as_ref())
        else {
            return McpAuthContext::default();
        };
        if runtime.read_config().account_profile != config.account_profile {
            return McpAuthContext::default();
        }
        McpAuthContext(runtime.workspace_mcp_auth_context(workspace))
    }
}
