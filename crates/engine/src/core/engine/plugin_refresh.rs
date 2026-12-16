use super::*;

#[derive(Default)]
pub(super) struct PluginRefresh {
    pub(super) changed: bool,
    reviewed_tools_visible: bool,
}

impl PluginRefresh {
    pub(super) fn annotate_answer(&self, response: &UserInputResponse, content: &mut String) {
        if !self.reviewed_tools_visible {
            *content = serde_json::json!({
                "answers": &response.answers,
                "plugin_status": "Enabled records the user's choice. The requested capability is unverified in this turn. Check available tools or skills before relying on it and report any blocker."
            }).to_string();
        }
    }
}

impl Engine {
    pub(super) fn current_extension_plugin_view(
        &self,
    ) -> Option<Arc<codewhale_plugins::PluginRegistry>> {
        self.extension_host
            .as_ref()
            .filter(|_| {
                self.config.features.enabled(Feature::ExtensionHost)
                    || self.plugin_registry.caller_selection().is_some()
            })
            .map(|attachment| attachment.plugin_view())
    }

    pub(super) async fn replace_runtime_plugin_tools(
        &mut self,
        tool_policy: &mut ToolSurfacePolicy,
        tool_catalog: &mut Vec<codewhale_models::Tool>,
        active_tool_names: &mut std::collections::HashSet<String>,
        desktop_plugin: Option<&str>,
    ) -> PluginRefresh {
        let Some(attachment) = self.extension_host.as_ref() else {
            return PluginRefresh::default();
        };
        let mut fresh_plugins = attachment.plugin_view();
        if let Some(name) = desktop_plugin {
            use codewhale_plugins::types::PluginScope;

            if self.child_host.is_some()
                || self.rlm_host.is_some()
                || self.api_config.runtime_chat_isolated
                || self.is_acp_turn()
                || self.host_profile != super::EngineHostProfile::Normal
                || self.cancel_token.is_cancelled()
                || fresh_plugins.workspace() != self.session.workspace
                || crate::extension_host::validate_caller_plugins(Some(&fresh_plugins)).is_err()
            {
                return PluginRefresh::default();
            }
            let reviewed = |plugins: &codewhale_plugins::PluginRegistry| {
                let mut matches = plugins
                    .list()
                    .into_iter()
                    .filter(|plugin| plugin.name() == name);
                matches.next().is_some_and(|plugin| {
                    plugin.active()
                        && matches!(plugin.scope, PluginScope::User | PluginScope::Builtin)
                }) && matches.next().is_none()
            };
            let current = Arc::clone(&fresh_plugins);
            let Ok(changed) = tokio::task::spawn_blocking(move || {
                current
                    .on_disk_catalog_changed()
                    .then(|| current.rediscover_for_workspace(current.workspace()))
            })
            .await
            else {
                return PluginRefresh::default();
            };
            if let Some(disk) = changed {
                if self.cancel_token.is_cancelled()
                    || disk.workspace() != self.session.workspace
                    || !reviewed(&disk)
                    || crate::extension_host::validate_caller_plugins(Some(&fresh_plugins)).is_err()
                {
                    return PluginRefresh::default();
                }
                crate::extension_host::plugins_changed(disk);
                fresh_plugins = attachment.plugin_view();
            }
            if self.cancel_token.is_cancelled()
                || fresh_plugins.workspace() != self.session.workspace
                || !reviewed(&fresh_plugins)
                || crate::extension_host::validate_caller_plugins(Some(&fresh_plugins)).is_err()
            {
                return PluginRefresh::default();
            }
        }
        let catalog_before = tool_catalog.clone();
        let active_before = active_tool_names.clone();
        self.plugin_registry = Arc::clone(&fresh_plugins);
        self.config.plugin_registry = Some(Arc::clone(&fresh_plugins));
        tool_policy
            .registry
            .set_plugin_registry(Some(Arc::clone(&fresh_plugins)));
        let previous_names = std::mem::take(&mut tool_policy.extension_tool_names);
        let previously_active: std::collections::HashSet<String> = previous_names
            .iter()
            .filter(|name| active_tool_names.contains(*name))
            .cloned()
            .collect();
        let prior_defer: std::collections::HashMap<String, Option<bool>> = tool_catalog
            .iter()
            .filter(|tool| previous_names.contains(&tool.name))
            .map(|tool| (tool.name.clone(), tool.defer_loading))
            .collect();
        for name in &previous_names {
            tool_policy.registry.remove_tool(name);
            active_tool_names.remove(name);
        }
        tool_catalog.retain(|tool| !previous_names.contains(&tool.name));

        let next_names: std::collections::HashSet<String> =
            if self.config.features.enabled(Feature::ExtensionHost) {
                attachment
                    .install_tools(&mut tool_policy.registry)
                    .into_iter()
                    .collect()
            } else {
                std::collections::HashSet::new()
            };

        let mut reviewed_tools_visible = false;
        if let Some(pool) = self.mcp_pool.as_ref().cloned() {
            let current_network = self.current_network_decider();
            let (rebound, changed) = {
                let mut pool = pool.lock().await;
                let generation = pool.current_catalog_generation();
                pool.set_network_policy(current_network);
                let result = if let Some(name) = desktop_plugin {
                    pool.bind_reviewed_plugin(Arc::clone(&fresh_plugins), name)
                        .map(Some)
                } else {
                    pool.bind_caller_plugins(Arc::clone(&fresh_plugins))
                        .map(|()| None)
                };
                (result, generation != pool.current_catalog_generation())
            };
            if let Ok(selected) = rebound {
                self.refresh_current_mcp_catalog(tool_policy, tool_catalog, active_tool_names)
                    .await;
                if changed || selected.is_none() {
                    if let Some(previous) = self.mcp_boot_task.take() {
                        previous.abort();
                    }
                    self.mcp_boot_in_flight = false;
                    self.mcp_boot_generation = None;
                }
                if let (Some(names), Some(plugin)) = (selected, desktop_plugin) {
                    if self.config.features.enabled(Feature::Mcp) {
                        reviewed_tools_visible = self
                            .connect_reviewed_plugin(
                                plugin,
                                names,
                                tool_policy,
                                tool_catalog,
                                active_tool_names,
                            )
                            .await;
                    }
                } else {
                    let _ = self
                        .start_mcp_session_boot(super::McpConnectRefresh::IfChanged)
                        .await;
                }
            }
        }

        let removed_only: std::collections::HashSet<String> =
            previous_names.difference(&next_names).cloned().collect();
        self.session
            .tool_activation_cache
            .remove_names(&removed_only);
        tool_policy.extension_tool_names = next_names;

        let always_load = self.effective_tools_always_load();
        let candidate_tools = self.child_host.as_ref().map_or_else(
            || tool_policy.registry.to_api_tools(),
            |child| {
                child
                    .authority
                    .tools_for_model(&tool_policy.registry, &child.authority.agent_type)
            },
        );
        let mut refreshed: Vec<codewhale_models::Tool> = candidate_tools
            .into_iter()
            .filter(|tool| {
                (tool_policy.extension_tool_names.contains(&tool.name)
                    || matches!(
                        tool.name.as_str(),
                        crate::extension_host::dsh_broker::ACT_TOOL
                            | crate::extension_host::dsh_network::SEND_TOOL
                    ))
                    && tool_policy.allows_tool(&tool.name)
                    && !tool_catalog
                        .iter()
                        .any(|existing| existing.name == tool.name)
            })
            .collect();
        refreshed.sort_by(|a, b| a.name.cmp(&b.name));
        for mut tool in refreshed {
            if tool_policy.extension_tool_names.contains(&tool.name) {
                if !previous_names.contains(&tool.name) {
                    tool.defer_loading = Some(false);
                    active_tool_names.insert(tool.name.clone());
                } else {
                    let defer = prior_defer
                        .get(&tool.name)
                        .copied()
                        .flatten()
                        .unwrap_or(false);
                    tool.defer_loading = Some(defer);
                    if previously_active.contains(&tool.name) || !defer {
                        active_tool_names.insert(tool.name.clone());
                    }
                }
            } else {
                let defer =
                    super::tool_catalog::should_default_defer_tool(&tool.name, &always_load);
                tool.defer_loading = Some(defer);
                if !defer {
                    active_tool_names.insert(tool.name.clone());
                }
            }
            tool_catalog.push(tool);
        }

        let changed = *tool_catalog != catalog_before || *active_tool_names != active_before;
        if changed {
            super::tool_catalog::configure_composition_entry(tool_catalog, None, &[]);
        } else {
            *tool_catalog = catalog_before;
        }
        PluginRefresh {
            changed,
            reviewed_tools_visible,
        }
    }

    async fn connect_reviewed_plugin(
        &mut self,
        plugin: &str,
        mut names: Vec<String>,
        policy: &ToolSurfacePolicy,
        catalog: &mut Vec<Tool>,
        active: &mut std::collections::HashSet<String>,
    ) -> bool {
        use crate::mcp::McpServerConfigExt;

        let Some(pool) = self.mcp_pool.as_ref().cloned() else {
            return false;
        };
        let context = policy.registry.context();
        let current = || {
            crate::extension_host::validate_caller_plugins(context.plugin_registry.as_deref())
                .is_ok()
        };
        let permitted = policy.mcp_discovery_filter();
        names.retain(|server| permitted(server));
        let mut wait = Self::MCP_BOOT_UI_WAIT.min(
            self.turn_wall_clock
                .budget()
                .saturating_sub(self.turn_wall_clock.spent()),
        );
        if let Some(deadline) = context.turn_deadline {
            wait = wait.min(deadline.saturating_duration_since(tokio::time::Instant::now()));
        }
        if names.is_empty() || !current() || wait.is_zero() || self.cancel_token.is_cancelled() {
            return false;
        }
        let posture = self.applied_runtime_authority();
        self.wait_for_named_mcp_boot(&names, wait, None).await;
        if !current()
            || self.cancel_token.is_cancelled()
            || (self.apply_pending_runtime_authority().await
                && self.applied_runtime_authority().narrows(&posture))
            || pool
                .lock()
                .await
                .validate_native_caller(context.plugin_registry.as_deref())
                .is_err()
        {
            return false;
        }
        self.refresh_current_mcp_catalog(policy, catalog, active)
            .await;
        if !current() || self.cancel_token.is_cancelled() {
            return false;
        }
        let Ok(pool) = pool.try_lock() else {
            return false;
        };
        let Some(servers) = self
            .plugin_registry
            .list()
            .into_iter()
            .find(|entry| entry.name() == plugin)
            .and_then(|entry| entry.manifest.mcp_servers.as_ref())
        else {
            return false;
        };
        let owners = pool.resolved_tool_servers();
        let connected = pool.connected_servers();
        !servers.is_empty()
            && servers.keys().all(|key| {
                let server = crate::mcp::qualified_plugin_server_name(plugin, key);
                names.contains(&server)
                    && connected.contains(&server.as_str())
                    && pool
                        .static_server_config(&server)
                        .and_then(|entry| entry.reviewed_plugin_source())
                        .is_some_and(|source| source.plugin_name() == plugin)
                    && catalog
                        .iter()
                        .any(|tool| owners.get(&tool.name) == Some(&server))
            })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tools::user_input::{UserInputAnswer, UserInputAnswerKind};

    #[test]
    fn desktop_plugin_approval_remains_typed_when_turn_tools_are_unverified() {
        let answer = UserInputResponse {
            answers: vec![UserInputAnswer {
                id: "plugin:github-workflow".to_owned(),
                kind: Some(UserInputAnswerKind::Choice),
                label: "Enabled".to_owned(),
                value: "Enabled".to_owned(),
            }],
        };
        let original = serde_json::to_string(&answer).unwrap();
        for changed in [false, true] {
            let mut content = original.clone();
            let refresh = PluginRefresh {
                changed,
                ..Default::default()
            };
            refresh.annotate_answer(&answer, &mut content);
            assert!(content.contains("unverified in this turn"));
            assert_eq!(
                serde_json::from_str::<UserInputResponse>(&content).unwrap(),
                answer
            );

            let mut ready = original.clone();
            PluginRefresh {
                changed,
                reviewed_tools_visible: true,
            }
            .annotate_answer(&answer, &mut ready);
            assert_eq!(ready, original);
        }
    }
}
