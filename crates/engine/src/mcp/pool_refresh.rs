use super::*;

impl McpPool {
    pub fn withholds_read_grants(&self) -> bool {
        self.read_grants_withheld
            || self
                .config_sources
                .first()
                .zip(self.workspace.as_deref())
                .is_some_and(|(path, workspace)| config_is_inside_workspace(path, workspace))
    }

    pub fn without_read_grants(mut self) -> Self {
        self.read_grants_withheld = true;
        self.config.delegated_operations.clear();
        self.config_hash = hash_mcp_config(&self.config);
        self
    }

    pub(super) fn with_inherited_limits(&self, mut config: McpConfig) -> McpConfig {
        if self.read_grants_withheld {
            config.delegated_operations.clear();
        }
        config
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
        if before.servers.len() == config.servers.len() || !self.config_matches(&before) {
            return false;
        }
        self.last_mtimes.clone_from(&fresh.last_mtimes);
        self.config_hash = fresh.config_hash;
        self.config = config.clone();
        let generation = self.catalog_generation.fetch_add(1, Ordering::SeqCst) + 1;
        for connection in self.connections.values_mut() {
            connection.catalog_generation = generation;
        }
        true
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

#[cfg(test)]
mod tests {
    use super::*;

    fn plugins(workspace: &Path) -> Arc<codewhale_plugins::PluginRegistry> {
        Arc::new(codewhale_plugins::PluginRegistry::empty(workspace))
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
