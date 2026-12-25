use super::*;

pub(super) struct PendingCatalogRefreshMeta {
    pub(super) server_name: String,
    lane: Arc<McpCallLane>,
    connect_sequence: u64,
    catalog_generation: u64,
    catalog_revision: u64,
    workspace_generation: Option<u64>,
}

pub(super) struct PendingCatalogRefresh {
    pub(super) meta: PendingCatalogRefreshMeta,
    leased: LeasedConnection,
}

pub(super) struct RefreshedCatalog {
    tools: Vec<McpTool>,
    resources: Vec<McpResource>,
    resource_templates: Vec<McpResourceTemplate>,
    prompts: Vec<McpPrompt>,
    skills: Vec<McpSkill>,
    catalog_fresh_until: Option<std::time::Instant>,
}

impl PendingCatalogRefresh {
    pub(super) async fn run(
        mut self,
    ) -> (PendingCatalogRefreshMeta, Result<RefreshedCatalog>, u64) {
        let discovery = self.leased.connection.discover_all().await;
        let next_request_id = self.leased.connection.request_id.load(Ordering::SeqCst);
        let outcome = discovery.map(|()| RefreshedCatalog {
            tools: std::mem::take(&mut self.leased.connection.tools),
            resources: std::mem::take(&mut self.leased.connection.resources),
            resource_templates: std::mem::take(&mut self.leased.connection.resource_templates),
            prompts: std::mem::take(&mut self.leased.connection.prompts),
            skills: std::mem::take(&mut self.leased.connection.skills),
            catalog_fresh_until: self.leased.connection.catalog_fresh_until,
        });
        let meta = self.meta;
        drop(self.leased);
        (meta, outcome, next_request_id)
    }
}

impl McpPool {
    pub(super) async fn take_single_catalog_refresh(
        &mut self,
        server_name: &str,
        turn: &mut Option<McpCallTurn>,
    ) -> std::result::Result<Option<PendingCatalogRefresh>, call_lease::LeaseError> {
        if !self.server_allowed(server_name) {
            return Ok(None);
        }
        let pool_catalog_generation = self.current_catalog_generation();
        let Some(conn) = self.connections.get_mut(server_name) else {
            return Ok(None);
        };
        if !conn.is_transport_ready()
            || conn.call_lane_busy()
            || !conn.catalog_needs_revalidation()
            || conn.catalog_generation != pool_catalog_generation
            || !conn.workspace_grant_is_current()
            || !conn.catalog_authorized()
        {
            return Ok(None);
        }
        let connect_sequence = conn.connect_sequence;
        let catalog_revision = conn.catalog_revision;
        let workspace_generation = conn.workspace_generation;
        let leased = conn.lease_for_call(turn.take()).await?;
        let lane = Arc::clone(&leased.lane);
        Ok(Some(PendingCatalogRefresh {
            meta: PendingCatalogRefreshMeta {
                server_name: server_name.to_string(),
                lane,
                connect_sequence,
                catalog_generation: pool_catalog_generation,
                catalog_revision,
                workspace_generation,
            },
            leased,
        }))
    }

    async fn take_stale_catalog_refreshes(&mut self) -> Vec<PendingCatalogRefresh> {
        let names: Vec<String> = self
            .connections
            .iter()
            .filter(|(name, connection)| {
                self.server_allowed(name)
                    && connection.is_transport_ready()
                    && !connection.call_lane_busy()
            })
            .map(|(name, _)| name.clone())
            .collect();
        let mut pending = Vec::new();
        for name in names {
            let mut turn = None;
            if let Ok(Some(refresh)) = self.take_single_catalog_refresh(&name, &mut turn).await {
                pending.push(refresh);
            }
        }
        pending
    }

    pub(super) fn apply_catalog_revalidation(
        &mut self,
        meta: PendingCatalogRefreshMeta,
        outcome: Result<RefreshedCatalog>,
        next_request_id: u64,
    ) -> Result<bool> {
        let pool_generation = self.current_catalog_generation();
        let server_allowed = self.server_allowed(&meta.server_name);
        let Some(conn) = self.connections.get_mut(&meta.server_name) else {
            return Ok(false);
        };
        if !conn.holds_call_lane(&meta.lane) || conn.connect_sequence != meta.connect_sequence {
            return Ok(false);
        }
        conn.request_id.fetch_max(next_request_id, Ordering::SeqCst);
        let refreshed = match outcome {
            Ok(refreshed) => refreshed,
            Err(error) => {
                tracing::debug!(
                    target: "mcp",
                    server = meta.server_name,
                    %error,
                    "MCP catalog revalidation failed"
                );
                conn.state = ConnectionState::Disconnected;
                return Err(error);
            }
        };
        if pool_generation != meta.catalog_generation
            || conn.catalog_generation != meta.catalog_generation
            || conn.catalog_revision != meta.catalog_revision
            || conn.workspace_generation != meta.workspace_generation
            || !conn.workspace_grant_is_current()
            || !conn.catalog_authorized()
            || !server_allowed
            || !conn.is_transport_ready()
        {
            return Ok(false);
        }
        let before = (
            serde_json::to_value(&conn.tools)?,
            serde_json::to_value(&conn.resources)?,
            serde_json::to_value(&conn.resource_templates)?,
            serde_json::to_value(&conn.prompts)?,
            serde_json::to_value(&conn.skills)?,
        );
        let after = (
            serde_json::to_value(&refreshed.tools)?,
            serde_json::to_value(&refreshed.resources)?,
            serde_json::to_value(&refreshed.resource_templates)?,
            serde_json::to_value(&refreshed.prompts)?,
            serde_json::to_value(&refreshed.skills)?,
        );
        conn.tools = refreshed.tools;
        conn.resources = refreshed.resources;
        conn.resource_templates = refreshed.resource_templates;
        conn.prompts = refreshed.prompts;
        conn.skills = refreshed.skills;
        conn.catalog_fresh_until = refreshed.catalog_fresh_until;
        conn.catalog_stale = false;
        let changed = before != after;
        if changed {
            conn.catalog_revision = conn.catalog_revision.wrapping_add(1);
        }
        Ok(changed)
    }
}

pub async fn revalidate_catalogs_unlocked(pool: &tokio::sync::Mutex<McpPool>) -> Vec<String> {
    let pending = pool.lock().await.take_stale_catalog_refreshes().await;
    if pending.is_empty() {
        return Vec::new();
    }
    let mut joins = tokio::task::JoinSet::new();
    for refresh in pending {
        joins.spawn(refresh.run());
    }
    let mut refreshed = Vec::new();
    while let Some(joined) = joins.join_next().await {
        let Ok((meta, outcome, next_request_id)) = joined else {
            continue;
        };
        let server_name = meta.server_name.clone();
        let mut guard = pool.lock().await;
        if let Ok(true) = guard.apply_catalog_revalidation(meta, outcome, next_request_id) {
            refreshed.push(server_name);
        }
    }
    refreshed
}
