use super::*;

impl McpPool {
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
            if self.server_allowed(server)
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
}
