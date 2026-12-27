//! Per-turn tool registry setup.
//!
//! This keeps mode/feature-specific registry construction out of the send path.

use super::*;
use crate::core::authority::shell_policy_for_mode;
use crate::tools::AgentToolSurfaceOptions;
use codewhale_agent_contract::worker_profile::ShellPolicy;

fn should_register_remember_tool(memory_enabled: bool) -> bool {
    memory_enabled
}

impl Engine {
    pub(super) async fn report_missing_mcp_config_path(&self) {
        if self.child_host.is_none()
            && self.session.mcp_config_path.as_os_str().is_empty()
            && codewhale_config::codewhale_home().is_err()
        {
            let _ = self
                .send_event(Event::status(format!(
                    "{}. Approved project servers still load.",
                    crate::mcp::MISSING_MCP_CONFIG_PATH
                )))
                .await;
        }
    }

    pub(super) async fn report_skipped_mcp_servers(&self, pool: &AsyncMutex<McpPool>) {
        let warnings = pool.lock().await.skipped_server_warnings();
        if !warnings.is_empty() {
            let message = format!("Warning: {}", warnings.join(". "));
            let _ = self.send_event(Event::status(message)).await;
        }
    }

    pub(super) fn agent_tool_surface_options(
        &self,
        shell_policy: ShellPolicy,
    ) -> AgentToolSurfaceOptions {
        let mut options = AgentToolSurfaceOptions::new(shell_policy);
        options.apply_patch_enabled = self.config.features.enabled(Feature::ApplyPatch);
        options.web_search_enabled = self.config.features.enabled(Feature::WebSearch);
        options.memory_tool_enabled = should_register_remember_tool(self.config.memory_enabled);
        if !self.config.features.enabled(Feature::ShellTool) {
            options.shell_policy = ShellPolicy::None;
        }
        options.vision_config = if self.config.features.enabled(Feature::VisionModel) {
            self.config.vision_config.clone()
        } else {
            None
        };
        options.speech_output_dir = self.config.speech_output_dir.clone();
        options.goal_state = Some(self.config.goal_state.clone());
        options.goal_complete_judge = self.config.goal_complete_judge;
        options.goal_blocked_judge = self.config.goal_blocked_judge;
        options.user_input_limits = self.config.user_input_limits;
        options.request_plugin_install_enabled = self.request_plugin_install_allowed();
        options
    }

    /// `request_plugin_install` returns a TUI slash command and is a
    /// proactive offer, so it exists only in the interactive TUI with
    /// contextual tips on (0.10.1 plugin offering policy, rules 3 and 11).
    /// Exec, ACP, and runtime-API hosts run with terminal chrome off. Applies
    /// to every mode's surface; a child agent receives it only when its tools
    /// list names it.
    fn request_plugin_install_allowed(&self) -> bool {
        self.config.terminal_chrome_enabled
            && codewhale_runtime::settings::Settings::load_read_only()
                .map(|settings| settings.contextual_tips)
                .unwrap_or(true)
    }

    #[cfg(test)]
    pub(super) fn build_turn_tool_registry_builder(
        &self,
        mode: AppMode,
        todo_list: SharedTodoList,
    ) -> ToolRegistryBuilder {
        self.build_turn_tool_registry_builder_for_route(
            mode,
            self.session.allow_shell,
            self.codewhale_client.clone(),
            &self.session.model,
            todo_list,
        )
    }

    /// Build the registry from the route and authority already resolved for
    /// this turn. Preview calls this before either is installed on the engine,
    /// so reading `self.session` here would describe the previous turn's shell
    /// posture, client, and model.
    #[allow(clippy::too_many_arguments)]
    pub(super) fn build_turn_tool_registry_builder_for_route(
        &self,
        mode: AppMode,
        allow_shell: bool,
        client: Option<CodewhaleClient>,
        model: &str,
        todo_list: SharedTodoList,
    ) -> ToolRegistryBuilder {
        let shell_policy = shell_policy_for_mode(mode, allow_shell && self.shell_tool_enabled());
        if mode != AppMode::Plan {
            let mut builder = ToolRegistryBuilder::new().with_agent_runtime_surface(
                client.clone(),
                model.to_string(),
                self.agent_tool_surface_options(shell_policy),
                todo_list,
            );
            if self.config.features.enabled(Feature::Mcp) {
                builder = builder.with_registry_mcp_sync_tool();
            }
            // `start_mcp_server` belongs to every executable mode. Keep its
            // handler aligned with the model catalog, which always loads the
            // tool while MCP is enabled. The former early return registered
            // it only in Plan mode, so Agent/Full Access advertised a tool
            // that could never cross the execution boundary.
            if let Some(ref pool) = self.mcp_pool {
                builder = builder
                    .with_runtime_mcp_tool(Arc::clone(pool))
                    .with_registry_mcp_start_tool(Arc::clone(pool));
            }
            return builder;
        }

        let mut builder = ToolRegistryBuilder::new()
            // Modes change authority, not the primitive tool identity.
            // Plan advertises the same file names as Work; the turn-loop
            // mode gate below the schema boundary blocks write/edit, and
            // the ToolContext carries ShellPolicy::None.
            .with_file_tools()
            .with_present_tool()
            .with_show_data_tool()
            .with_search_tools()
            // Compaction replaces history in Plan exactly as it does in Work,
            // so the archive read tool has to exist there too or the summary
            // header would point at a name this mode never advertises.
            .with_compaction_archive_tools()
            .with_git_tools()
            .with_git_history_tools()
            .with_read_media_tool()
            .with_skill_tools()
            .with_codewhale_info_tool()
            .with_validation_tools()
            .with_handle_tools()
            .with_runtime_read_only_task_tools()
            .with_todo_tool(todo_list)
            .with_goal_tools(
                self.config.goal_state.clone(),
                crate::tools::goal::GoalGate::from_flags(
                    self.config.goal_complete_judge,
                    self.config.goal_blocked_judge,
                    None,
                ),
            );

        if self.shell_tool_enabled() {
            builder = builder.with_foreground_shell_tools();
        }

        builder = builder
            .with_review_tool(client.clone(), model.to_string())
            .with_user_input_tool(self.config.user_input_limits);

        if self.config.features.enabled(Feature::WebSearch) {
            builder = builder.with_web_tools();
        }

        // Register the `remember` tool only when the user has opted in to
        // user-memory (#489). Without that opt-in the tool would always
        // fail; surfacing it would just waste catalog slots.
        if should_register_remember_tool(self.config.memory_enabled) {
            builder = builder.with_remember_tool().with_native_memory_tools();
        }

        // Register image_analyze tool when vision_model is configured and feature enabled.
        if self.config.features.enabled(Feature::VisionModel)
            && let Some(ref vision_config) = self.config.vision_config
        {
            builder = builder.with_vision_tools(vision_config.clone(), client.clone());
        }

        // Register the `notify` tool unconditionally (#1322). Interactive and
        // headless entry points install the merged notification policy before
        // tool setup, including method=off, quiet/category, and attention.
        // The tool returns a truthful suppressed/delivered receipt.
        builder = builder.with_notify_tool();

        if self.request_plugin_install_allowed() {
            builder = builder.with_request_plugin_install_tool();
        }

        // Register the `registry_sync` tool for fetching and caching
        // MCP Registry server metadata. Rides on `Feature::Mcp` — the same
        // flag that gates the rest of the MCP system (defaults to enabled;
        // opt out via `[features]` in config.toml).
        if self.config.features.enabled(Feature::Mcp) {
            builder = builder.with_registry_mcp_sync_tool();
        }

        // Register the start_mcp_server tool so LLM can dynamically start
        // MCP servers from conversation context. Only when the pool has been
        // initialized (lazy via ensure_mcp_pool).
        if let Some(ref pool) = self.mcp_pool {
            builder = builder
                .with_runtime_mcp_tool(Arc::clone(pool))
                .with_registry_mcp_start_tool(Arc::clone(pool));
        }

        builder
    }
}

#[cfg(test)]
mod tests {
    use super::should_register_remember_tool;
    use crate::core::engine::{Config, Engine, EngineConfig};
    use codewhale_config::AppMode;
    use codewhale_runtime::features::Feature;

    #[test]
    fn shell_tool_feature_suppresses_agent_and_plan_registration_and_execution() {
        let dir = tempfile::tempdir().unwrap();
        let _home = crate::test_support::SealedHome::at(dir.path());
        let mut config = EngineConfig {
            workspace: dir.path().to_path_buf(),
            snapshots_enabled: false,
            memory_enabled: false,
            ..Default::default()
        };
        config.features.disable(Feature::ShellTool);
        let (engine, _handle) = Engine::new(config, &Config::default());
        for mode in [AppMode::Agent, AppMode::Plan] {
            let registry = engine
                .build_turn_tool_registry_builder(mode, engine.config.todos.clone())
                .build(engine.build_tool_context(mode, false));
            for name in ["bash", "Bash", "exec_shell", "task_shell_wait"] {
                assert!(!registry.contains(name), "{mode:?}: {name}");
            }
            assert!(
                registry
                    .to_api_tools()
                    .iter()
                    .all(|tool| !crate::core::engine::tool_catalog::is_shell_tool_name(&tool.name))
            );
        }
        let registry = engine
            .build_turn_tool_registry_builder(AppMode::Agent, engine.config.todos.clone())
            .build(engine.build_tool_context(AppMode::Agent, false));
        let error = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap()
            .block_on(registry.execute_full("bash", serde_json::json!({"command":"true"})))
            .unwrap_err();
        assert!(matches!(
            error,
            crate::tools::spec::ToolError::NotAvailable { .. }
        ));
    }

    #[test]
    fn remember_tool_registration_requires_memory_opt_in() {
        assert!(should_register_remember_tool(true));
        assert!(!should_register_remember_tool(false));
    }
}
