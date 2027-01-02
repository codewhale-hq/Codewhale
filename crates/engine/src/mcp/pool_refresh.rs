use super::*;

#[derive(Clone, Debug, Default)]
pub struct McpCallBinding {
    pub always: Option<u64>,
    pub sign_in: Option<u64>,
    pub account: Option<account_connector::AccountCall>,
}

#[derive(Debug, Default)]
pub(crate) struct McpSignIns {
    servers: HashMap<String, u64>,
    tools: HashMap<String, u64>,
}

impl McpSignIns {
    pub(crate) fn of(&self, name: &str, named_server: Option<&str>) -> Option<u64> {
        match name {
            "mcp_read_resource" | "read_mcp_resource" | "mcp_get_prompt" => {
                self.servers.get(named_server?)
            }
            _ => self.tools.get(name),
        }
        .copied()
    }
}

#[derive(Clone, Debug, Default)]
pub struct McpReadScope {
    ancestors: Vec<PathBuf>,
    withheld: bool,
}

impl McpReadScope {
    pub(crate) fn include(&mut self, path: &Path, workspace: &Path) {
        let workspace = normalize_workspace_path(workspace);
        if !self.ancestors.contains(&workspace) {
            self.ancestors.push(workspace);
        }
        self.withheld = self.withholds(path);
    }

    pub(crate) fn withholds(&self, path: &Path) -> bool {
        self.withheld
            || self
                .ancestors
                .iter()
                .any(|root| config_is_inside_workspace(path, root))
    }

    pub(super) fn limit(&self, path: &Path, mut config: McpConfig) -> McpConfig {
        if !config.delegated_operations.is_empty() && self.withholds(path) {
            config.delegated_operations.clear();
        }
        config
    }
}

impl McpPool {
    #[cfg(test)]
    pub(crate) fn withholds_read_grants(&self) -> bool {
        self.config_sources.first().is_some_and(|path| {
            self.read_scope.withholds(path)
                || self
                    .workspace
                    .as_deref()
                    .is_some_and(|root| config_is_inside_workspace(path, root))
        })
    }

    pub(crate) fn with_read_scope(mut self, scope: McpReadScope) -> Self {
        if let Some(path) = self.config_sources.first() {
            self.config = scope.limit(path, self.config);
            self.config_hash = hash_mcp_config(&self.config);
        }
        self.read_scope = scope;
        self
    }

    pub fn server_matches_snapshot(&self, config: &McpConfig, name: &str) -> bool {
        mcp_server_identity(&self.config, name) == mcp_server_identity(config, name)
            && self
                .config
                .servers
                .get(name)
                .map(|entry| entry.runtime_added)
                == config.servers.get(name).map(|entry| entry.runtime_added)
    }

    pub fn admit_global_additions(
        &mut self,
        fresh: &Self,
        origins: &HashMap<String, &'static str>,
    ) -> bool {
        if self.workspace != fresh.workspace
            || self.config_sources != fresh.config_sources
            || !Arc::ptr_eq(&self.dynamic_servers, &fresh.dynamic_servers)
            || !fresh.config_sources_unchanged()
        {
            return false;
        }
        let config = &fresh.config;
        let dynamic = self.dynamic_servers.read();
        let mut before = config.clone();
        before.servers.retain(|name, entry| {
            self.config.servers.contains_key(name)
                || origins.get(name) != Some(&"global")
                || entry.reviewed_plugin_source().is_some()
                || entry.runtime_added
                || dynamic.contains_key(name)
        });
        drop(dynamic);
        if before.servers.len() == config.servers.len() || !self.config_matches(&before) {
            return false;
        }
        self.last_mtimes.clone_from(&fresh.last_mtimes);
        self.config_hash = fresh.config_hash;
        self.config = config.clone();
        self.skipped_servers.clone_from(&fresh.skipped_servers);
        self.abort_background_connects();
        self.advance_catalog();
        true
    }

    pub(super) fn advance_catalog(&mut self) {
        let generation = self
            .catalog_generation
            .fetch_add(1, Ordering::SeqCst)
            .wrapping_add(1);
        for connection in self.connections.values_mut() {
            connection.catalog_generation = generation;
        }
    }

    pub fn can_refresh_reviewed_plugin(&self, config: &McpConfig, server: &str) -> bool {
        let Some(plugin) = config
            .servers
            .get(server)
            .and_then(|s| s.reviewed_plugin_source())
        else {
            return false;
        };
        if !self.config_sources_unchanged() {
            return false;
        }
        let same_source = |source: &ReviewedPluginMcpSource| {
            let a = &source.authority;
            let b = &plugin.authority;
            a.plugin_id == b.plugin_id
                && a.plugin_name == b.plugin_name
                && a.workspace == b.workspace
                && a.state_path == b.state_path
                && a.source_manifest == b.source_manifest
                && a.managed_policy_path == b.managed_policy_path
                && a.managed_policy_source == b.managed_policy_source
        };
        let dynamic = self.dynamic_servers.read();
        let mut before = config.clone();
        for (name, entry) in &config.servers {
            if let Some(source) = entry.reviewed_plugin_source()
                && source.plugin_name() == plugin.plugin_name()
            {
                if source.authority != plugin.authority || dynamic.contains_key(name) {
                    return false;
                }
                before.servers.remove(name);
            }
        }
        for (name, entry) in &self.config.servers {
            if let Some(source) = entry.reviewed_plugin_source()
                && source.plugin_name() == plugin.plugin_name()
                && (!same_source(source)
                    || dynamic.contains_key(name)
                    || before.servers.insert(name.clone(), entry.clone()).is_some())
            {
                return false;
            }
        }
        self.config_matches(&before)
    }

    pub(crate) fn bind_reviewed_plugin(
        &mut self,
        plugins: Arc<codewhale_plugins::PluginRegistry>,
        name: &str,
    ) -> Result<Vec<String>> {
        let mut previous: HashMap<_, _> = self
            .connections
            .iter()
            .filter(|(server, connection)| self.server_allowed(server) && connection.is_ready())
            .map(|(server, connection)| {
                (
                    server.clone(),
                    mcp_configured_server_identity(
                        self.config.timeouts,
                        server,
                        connection.config(),
                    ),
                )
            })
            .collect();
        for server in &self.connecting {
            if self.is_server_connecting(server)
                && self.server_allowed(server)
                && let Some(config) = self.server_config(server)
            {
                previous.entry(server.clone()).or_insert_with(|| {
                    mcp_configured_server_identity(self.config.timeouts, server, &config)
                });
            }
        }
        let generation = self.current_catalog_generation();
        let workspace = self.workspace.clone();
        let live = std::mem::take(&mut self.connections);
        let result = self.bind_caller_plugins(plugins);
        if generation == self.current_catalog_generation() {
            self.connections = live;
        } else {
            let handoff = McpHandoff {
                auth_context: Arc::clone(&self.auth_context),
                workspace,
                backend: self.backend,
                connections: live
                    .into_iter()
                    .filter_map(|(server, connection)| {
                        let identity = previous.get(&server)?;
                        Self::handoff_eligible(identity, &connection)
                            .then(|| (server, identity.clone(), connection))
                    })
                    .collect(),
            };
            self.adopt_handoff(handoff);
        }
        result?;
        Ok(self
            .enabled_server_names()
            .into_iter()
            .filter(|server| {
                self.server_config(server).is_some_and(|config| {
                    config
                        .reviewed_plugin_source()
                        .is_some_and(|source| source.plugin_name() == name)
                        || previous.get(server).is_some_and(|identity| {
                            identity
                                == &mcp_configured_server_identity(
                                    self.config.timeouts,
                                    server,
                                    &config,
                                )
                        })
                })
            })
            .collect())
    }

    fn handoff_eligible(identity: &McpServerIdentity, connection: &McpConnection) -> bool {
        identity.1.is_none()
            && connection.config().url.is_none()
            && !connection
                .config()
                .env
                .values()
                .any(|value| value.contains("${"))
            && connection.is_transport_ready()
    }

    pub fn retire_for_handoff(&mut self) -> McpHandoff {
        self.retired = true;
        self.abort_background_connects();
        let connections = std::mem::take(&mut self.connections)
            .into_iter()
            .filter_map(|(name, connection)| {
                let identity = mcp_server_identity(&self.config, &name)?;
                Self::handoff_eligible(&identity, &connection)
                    .then_some((name, identity, connection))
            })
            .collect();
        McpHandoff {
            auth_context: Arc::clone(&self.auth_context),
            workspace: self.workspace.clone(),
            backend: self.backend,
            connections,
        }
    }

    pub fn adopt_handoff(&mut self, handoff: McpHandoff) -> usize {
        if self.retired
            || handoff.workspace != self.workspace
            || handoff.backend != self.backend
            || !Arc::ptr_eq(&handoff.auth_context, &self.auth_context)
        {
            return 0;
        }
        let generation = self.current_catalog_generation();
        let mut adopted = 0;
        for (name, identity, mut connection) in handoff.connections {
            if mcp_server_identity(&self.config, &name).as_ref() != Some(&identity)
                || !connection.is_transport_ready()
            {
                continue;
            }
            connection.catalog_generation = generation;
            if self.store_ready_connection(name, connection).is_ok() {
                adopted += 1;
            }
        }
        adopted
    }

    pub(crate) fn set_supervisor_tx(
        &mut self,
        tx: Option<tokio::sync::mpsc::WeakSender<McpSupervisorUpdate>>,
    ) {
        self.supervisor_tx = tx;
    }

    pub(crate) fn background_settled_revision(&self) -> u64 {
        self.background_settled_revision
    }

    pub(crate) fn is_background_connecting(&self, name: &str) -> bool {
        self.background_connecting.contains_key(name)
    }

    pub(crate) fn register_background_connects(
        &mut self,
        names: &HashSet<String>,
    ) -> (
        u64,
        tokio_util::sync::CancellationToken,
        Option<tokio::sync::mpsc::WeakSender<McpSupervisorUpdate>>,
    ) {
        self.next_background_connect_id = self.next_background_connect_id.wrapping_add(1).max(1);
        let token = self.next_background_connect_id;
        let batch_cancel = self.background_cancel.child_token();
        for name in names {
            self.background_connecting.insert(name.clone(), token);
        }
        (token, batch_cancel, self.supervisor_tx.clone())
    }

    pub(crate) fn settle_background_connect(
        &mut self,
        token: u64,
        catalog_generation: u64,
        name: String,
        result: Result<McpConnection>,
    ) -> BackgroundConnectSettlement {
        if self.retired {
            return BackgroundConnectSettlement::Stale;
        }
        if let Err(error) = self.refresh_config_if_changed() {
            return BackgroundConnectSettlement::ConfigReloadError(format_mcp_error_for_display(
                &error,
            ));
        }
        if self.current_catalog_generation() != catalog_generation {
            return BackgroundConnectSettlement::Stale;
        }
        if self.background_connecting.get(&name) != Some(&token) {
            return BackgroundConnectSettlement::Superseded;
        }
        self.background_connecting.remove(&name);
        if self
            .connections
            .get(&name)
            .is_some_and(McpConnection::is_ready)
        {
            self.settle_connecting(&name, pool_connect::InFlightConnectState::Ready);
            return BackgroundConnectSettlement::Superseded;
        }
        let mut update = McpSupervisorUpdate::default();
        let stored =
            result.and_then(|connection| self.store_ready_connection(name.clone(), connection));
        self.background_settled_revision = self.background_settled_revision.wrapping_add(1);
        if let Err(error) = stored {
            self.note_connect_failure(&name, &error);
            update
                .failed
                .push((name, format_mcp_error_for_display(&error)));
        } else {
            update.recovered.push(name);
        }
        BackgroundConnectSettlement::Update(update)
    }

    pub(crate) fn finish_background_connects(&mut self, token: u64, remaining: &HashSet<String>) {
        for name in remaining {
            if self.background_connecting.get(name) == Some(&token) {
                self.background_connecting.remove(name);
                self.settle_connecting(name, pool_connect::InFlightConnectState::Cancelled);
            }
        }
    }

    pub(crate) fn abort_background_connects(&mut self) {
        self.background_cancel.cancel();
        self.background_cancel = tokio_util::sync::CancellationToken::new();
        self.background_connects.abort_all();
        while self.background_connects.try_join_next().is_some() {}
        let drained: Vec<String> = self
            .background_connecting
            .drain()
            .map(|(name, _)| name)
            .collect();
        for name in drained {
            self.settle_connecting(&name, pool_connect::InFlightConnectState::Cancelled);
        }
    }

    pub(crate) fn abort_background_connect_for(&mut self, server_name: &str) {
        if self.background_connecting.remove(server_name).is_some() {
            self.settle_connecting(server_name, pool_connect::InFlightConnectState::Cancelled);
            if self.background_connecting.is_empty() {
                self.background_cancel.cancel();
                self.background_cancel = tokio_util::sync::CancellationToken::new();
                self.background_connects.abort_all();
                while self.background_connects.try_join_next().is_some() {}
            }
        }
    }

    #[cfg(test)]
    pub(crate) fn set_test_sign_in(&mut self, server: &str, sign_in: u64) {
        if let Some(connection) = self.connections.get_mut(server) {
            connection.sign_in = Some(sign_in);
        }
    }

    pub(crate) fn sign_ins(&self) -> McpSignIns {
        let mut sign_ins = McpSignIns::default();
        for (server, connection) in &self.connections {
            let Some(sign_in) = connection.sign_in else {
                continue;
            };
            sign_ins.servers.insert(server.clone(), sign_in);
            for tool in connection.tools() {
                let name = format!("mcp_{server}_{}", tool.name);
                sign_ins.tools.insert(name, sign_in);
            }
        }
        sign_ins
    }

    pub(crate) fn sign_in_of(&self, name: &str, named_server: Option<&str>) -> Option<u64> {
        self.sign_ins().of(name, named_server)
    }

    pub fn set_network_policy(&mut self, policy: Option<NetworkPolicyDecider>) {
        self.network_policy = policy;
    }

    pub fn drop_connection_for_auth_change(&mut self, server_name: &str) {
        self.abort_background_connect_for(server_name);
        self.settle_connecting(server_name, pool_connect::InFlightConnectState::Cancelled);
        self.auth_changed
            .insert(server_name.to_string(), next_authority_sequence());
        self.drop_connection(server_name, "authentication changed");
        self.needs_auth_servers.remove(server_name);
        self.connect_backoff.remove(server_name);
    }

    pub(super) fn ensure_connect_still_authorized(
        &self,
        name: &str,
        connection: &McpConnection,
    ) -> Result<()> {
        anyhow::ensure!(
            self.auth_changed
                .get(name)
                .is_none_or(|changed| connection.connect_sequence > *changed),
            "MCP authentication changed while connecting {name}; retry"
        );
        anyhow::ensure!(
            self.network_allows(&connection.config),
            "MCP server {name} is no longer allowed by network policy"
        );
        Ok(())
    }

    fn network_allows(&self, config: &McpServerConfig) -> bool {
        let (Some(decider), Some(url)) = (self.network_policy.as_ref(), config.url.as_deref())
        else {
            return true;
        };
        host_from_url(url)
            .is_none_or(|host| matches!(decider.evaluate(&host, "mcp"), Decision::Allow))
    }

    /// Compare against the freshly authorized merged configuration without
    /// reloading or disconnecting any sibling transport.
    pub fn config_matches(&self, config: &McpConfig) -> bool {
        hash_mcp_config(config) == self.config_hash
            && self.config.servers.len() == config.servers.len()
            && config.servers.iter().all(|(name, entry)| {
                self.config.servers.get(name).is_some_and(|prior| {
                    prior.runtime_added == entry.runtime_added
                        && prior.reviewed_plugin_source().map(|p| &p.authority)
                            == entry.reviewed_plugin_source().map(|p| &p.authority)
                })
            })
    }

    /// Whether every configured MCP source still has the mtime this pool last
    /// read, i.e. whether `connect_all` would find anything new.
    ///
    /// Stats files; never reads, parses, reloads, or drops a connection. A
    /// pool with no configured source is trivially unchanged.
    pub fn config_sources_unchanged(&self) -> bool {
        if self.config_sources.is_empty() {
            return true;
        }
        let current: Vec<_> = self
            .config_sources
            .iter()
            .map(|path| mcp_config_mtime(path))
            .collect();
        current == self.last_mtimes
    }

    /// Graceful shutdown of every connection in the pool: send SIGTERM to
    /// each stdio child and give them a short grace period before drop
    /// fires SIGKILL. Whalescale#420.
    ///
    /// Call from the TUI exit path *before* dropping the pool to give
    /// MCP servers a chance to flush state. The fallback Drop on
    /// `StdioTransport` still sends SIGTERM if this never runs, so even
    /// abnormal exits avoid leaking PIDs without a signal.
    pub async fn shutdown_all(&mut self) {
        self.abort_background_connects();
        while self.background_connects.join_next().await.is_some() {}
        let names: Vec<String> = self.connections.keys().cloned().collect();
        for name in names {
            if let Some(conn) = self.connections.get_mut(&name) {
                conn.transport.shutdown().await;
            }
        }
        self.connections.clear();
    }
}

pub(crate) enum BackgroundConnectSettlement {
    Update(McpSupervisorUpdate),
    Superseded,
    Stale,
    ConfigReloadError(String),
}

static AUTHORITY_SEQUENCE: AtomicU64 = AtomicU64::new(1);

pub(super) fn next_authority_sequence() -> u64 {
    AUTHORITY_SEQUENCE.fetch_add(1, Ordering::SeqCst)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn plugins(workspace: &Path) -> Arc<codewhale_plugins::PluginRegistry> {
        Arc::new(codewhale_plugins::PluginRegistry::empty(workspace))
    }

    #[test]
    fn a_connect_that_predates_an_auth_or_policy_change_is_not_published() {
        let server = |url: &str| {
            serde_json::from_value::<McpServerConfig>(serde_json::json!({ "url": url })).unwrap()
        };
        let mut pool = McpPool::new(McpConfig {
            delegated_operations: Default::default(),
            servers: ["signed", "other"]
                .into_iter()
                .map(|name| {
                    (
                        name.to_string(),
                        server(&format!("https://{name}.example/mcp")),
                    )
                })
                .collect(),
            timeouts: McpTimeouts::default(),
        });
        let started = |pool: &McpPool, name: &str| {
            let config = pool.server_config(name).unwrap();
            let mut connection = McpConnection::ready_for_tests(name, config);
            connection.auth_context = pool.auth_context();
            connection.catalog_generation = pool.current_catalog_generation();
            connection.connect_sequence = next_authority_sequence();
            connection
        };
        let generation = pool.current_catalog_generation();

        let signed = started(&pool, "signed");
        let other = started(&pool, "other");
        pool.connecting.insert("signed".to_string());
        pool.drop_connection_for_auth_change("signed");
        assert!(!pool.connecting.contains("signed"));
        assert_eq!(pool.current_catalog_generation(), generation);
        let error = pool
            .store_ready_connection("signed".to_string(), signed)
            .unwrap_err();
        assert!(
            error.to_string().contains("authentication changed"),
            "{error}"
        );
        pool.store_ready_connection("other".to_string(), other)
            .unwrap();
        let fresh = started(&pool, "signed");
        pool.store_ready_connection("signed".to_string(), fresh)
            .unwrap();

        let stale = started(&pool, "other");
        pool.set_network_policy(Some(NetworkPolicyDecider::with_default_audit(
            codewhale_net::network_policy::NetworkPolicy {
                default: codewhale_net::network_policy::DecisionToml::Deny,
                ..Default::default()
            },
        )));
        let queued = started(&pool, "other");
        for connection in [stale, queued] {
            let error = pool
                .store_ready_connection("other".to_string(), connection)
                .unwrap_err();
            assert!(error.to_string().contains("network policy"), "{error}");
        }
    }

    #[test]
    fn session_paths_are_validated_before_loading_or_switching() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().canonicalize().unwrap();
        let relative = Path::new("relative.json");
        assert!(load_config_with_workspace(relative, &root).is_err());
        let absolute = root.join("session.json");
        let mut pool = McpPool::from_config_path_with_workspace(&absolute, &root).unwrap();
        assert!(
            pool.switch_workspace_config_source(relative, &root, plugins(&root))
                .is_err()
        );
        assert_eq!(pool.config_sources[0], absolute);
    }

    #[test]
    fn a_nested_pool_checks_all_workspaces_when_its_config_appears() {
        let dir = tempfile::tempdir().unwrap();
        let base = dir.path().canonicalize().unwrap();
        let [root, child, nested] = ["root", "child", "nested"].map(|name| base.join(name));
        for workspace in [&root, &child, &nested] {
            fs::create_dir(workspace).unwrap();
        }
        let path = child.join("custom.json");
        let parent = McpPool::from_config_path_with_workspace(&path, &root).unwrap();
        let middle = parent.fork_for_plugins(plugins(&child)).unwrap();
        let mut leaf = middle.fork_for_plugins(plugins(&nested)).unwrap();
        let settings = serde_json::json!({
            "servers": {"books": {"url": "https://catalog.invalid/mcp"}},
            "delegated_operations": {"books": {"read": {
                "effect": "read", "binding_sha256": "fixture", "input_schema": {}
            }}}
        });
        fs::write(&path, settings.to_string()).unwrap();
        leaf.force_reload_config_sources().unwrap();
        assert_eq!(leaf.server_names(), ["books"]);
        assert!(leaf.config.delegated_operations.is_empty());
        assert!(
            !load_config_with_workspace(&path, &root)
                .unwrap()
                .delegated_operations
                .is_empty()
        );
    }

    #[test]
    fn a_fork_keeps_the_read_grant_decision_of_its_session() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().canonicalize().unwrap();
        let (session, elsewhere) = (root.join("session"), root.join("elsewhere"));
        fs::create_dir_all(&session).unwrap();
        fs::create_dir_all(&elsewhere).unwrap();
        let settings = serde_json::json!({
            "servers": {"books": {"url": "https://catalog.invalid/mcp"}},
            "delegated_operations": {"books": {"read": {
                "effect": "read",
                "binding_sha256": "fixture",
                "input_schema": {}
            }}}
        })
        .to_string();
        for (path, withheld) in [
            (session.join("mcp.json"), true),
            (root.join("mcp.json"), false),
        ] {
            fs::write(&path, &settings).unwrap();
            let parent = McpPool::from_config_path_with_workspace_and_plugins_and_auth_context(
                &path,
                &session,
                plugins(&session),
                McpPool::new(McpConfig::default()).auth_context(),
            )
            .unwrap();
            assert_eq!(parent.withholds_read_grants(), withheld);
            let mut fork = parent.fork_for_plugins(plugins(&elsewhere)).unwrap();
            assert_eq!(fork.withholds_read_grants(), withheld);
            assert_eq!(fork.config.delegated_operations.is_empty(), withheld);
            fork.force_reload_config_sources().unwrap();
            assert_eq!(fork.config.delegated_operations.is_empty(), withheld);
            assert_eq!(fork.server_names(), ["books"]);
        }
    }
}
