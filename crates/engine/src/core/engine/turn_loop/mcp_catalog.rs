//! Refresh the MCP catalog under the current turn policy.

use super::*;

impl Engine {
    /// A connection completed during inference must be discoverable in this
    /// turn. Request preparation keeps the guard until the matching connection
    /// state is captured. A tool batch only needs the refreshed catalog.
    pub(in crate::core::engine) async fn refresh_boot_mcp_catalog(
        &mut self,
        policy: &ToolSurfacePolicy,
        catalog: &mut Vec<Tool>,
        active: &mut std::collections::HashSet<String>,
    ) -> Option<tokio::sync::OwnedMutexGuard<McpPool>> {
        if self.is_acp_turn() {
            return None;
        }
        self.drain_mcp_boot_updates().await;
        let pool = self.lock_current_mcp_pool().await?;
        self.apply_current_mcp_catalog(&pool, policy, catalog, active);
        Some(pool)
    }

    async fn lock_current_mcp_pool(&mut self) -> Option<tokio::sync::OwnedMutexGuard<McpPool>> {
        if !self.config.features.enabled(Feature::Mcp) {
            return None;
        }
        Some(self.mcp_pool.clone()?.lock_owned().await)
    }

    pub(in crate::core::engine) async fn refresh_current_mcp_catalog(
        &mut self,
        policy: &ToolSurfacePolicy,
        catalog: &mut Vec<Tool>,
        active: &mut std::collections::HashSet<String>,
    ) -> bool {
        let Some(pool) = self.lock_current_mcp_pool().await else {
            return false;
        };
        self.apply_current_mcp_catalog(&pool, policy, catalog, active)
    }

    fn apply_current_mcp_catalog(
        &mut self,
        pool: &McpPool,
        policy: &ToolSurfacePolicy,
        catalog: &mut Vec<Tool>,
        active: &mut std::collections::HashSet<String>,
    ) -> bool {
        let mut refreshed = pool.to_api_tools();
        let universe = pool.model_tool_names(&refreshed);
        // A config/authority change during handshake can remove a server;
        // `replace_runtime_mcp_tools` owns every MCP name already in the
        // catalog, so its previous names leave this turn's catalog too.
        if let Some(child) = &self.child_host {
            refreshed = child
                .authority
                .connected_mcp_tools_for_model(&policy.registry, refreshed);
        }
        refreshed.retain(|tool| policy.allows_tool(&tool.name));
        let always_load = self.effective_tools_always_load();
        let changed = replace_runtime_mcp_tools(
            catalog,
            active,
            &universe,
            refreshed,
            self.current_mode,
            &always_load,
            self.turn_tool_surface_budget
                .unwrap_or(crate::model_profile::ToolSurfaceBudget::Standard),
        );
        if changed {
            self.session.pending_prefix_change_reason = Some("mcp-session-boot".to_string());
        }
        changed
    }
}
