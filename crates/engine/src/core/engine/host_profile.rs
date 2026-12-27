//! Local narrowing for the existing Engine. It grants no authority.
use super::*;
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum EngineHostProfile {
    #[default]
    Normal,
    Acp,
    Headless,
    Rlm,
    Child,
}
impl EngineHostProfile {
    pub fn is_acp(self) -> bool {
        self == Self::Acp
    }

    pub fn is_headless(self) -> bool {
        self == Self::Headless
    }
}
/// Additional local narrowing on one exact admitted control. Neither request
/// JSON nor persistent configuration can choose it. Inherit preserves the base
/// host's ceiling (including Child); Acp never replaces that base authority.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum TurnNarrowing {
    #[default]
    Inherit,
    Acp,
}
impl TurnNarrowing {
    pub fn is_acp(self) -> bool {
        self == Self::Acp
    }
    pub fn request_fingerprint(self, ordinary: String) -> String {
        match self {
            Self::Inherit => ordinary,
            Self::Acp => codewhale_runtime::hashing::sha256_hex(format!(
                "runtime-turn-narrowing\u{1f}acp\u{1f}{ordinary}"
            )),
        }
    }
}
impl Engine {
    pub(super) fn is_acp_turn(&self) -> bool {
        self.host_profile.is_acp() || self.turn_narrowing.is_acp()
    }

    pub(super) async fn acp_turn_tool_build(
        &mut self,
        authority: &TurnAuthority,
        route: &TurnRouteContext,
        allowed: Option<Vec<String>>,
        mcp_access: McpAccess,
    ) -> TurnToolBuild {
        let ext_enabled = self.config.features.enabled(Feature::ExtensionHost);
        let creator_eligible = self.creator_eligible();
        let is_creator =
            crate::conversation_modes::is_creator(self.session.agent_preset.as_deref());
        if let Some(attachment) = self
            .extension_host
            .as_ref()
            .filter(|_| ext_enabled || creator_eligible)
        {
            let first_sync_wait = attachment.first_sync_wait(EXTENSION_FIRST_SYNC_WAIT);
            if ext_enabled {
                if attachment.selection_settled()
                    && (!creator_eligible || !is_creator || attachment.creator_ready())
                {
                    attachment.sync_in_background();
                } else {
                    attachment.sync_within(first_sync_wait).await;
                }
            } else if creator_eligible {
                if is_creator && !attachment.creator_ready() {
                    attachment.sync_creator_within(first_sync_wait).await;
                } else {
                    attachment.sync_creator_in_background();
                }
            }
        }
        let mcp = if self.config.features.enabled(Feature::Mcp) {
            if mcp_access.may_connect() {
                self.wait_for_mcp_boot().await;
                let tools = self.mcp_tools().await;
                let server_count = match self.mcp_pool.as_ref() {
                    Some(pool) => pool.lock().await.connected_servers().len(),
                    None => 0,
                };
                McpToolState::Live {
                    tools,
                    server_count,
                }
            } else {
                self.passive_mcp_snapshot().await
            }
        } else {
            McpToolState::Disabled
        };
        self.acp_tool_build_with_mcp(authority, route, allowed, mcp)
    }

    #[cfg(test)]
    pub(super) fn acp_tool_build(
        &self,
        authority: &TurnAuthority,
        route: &TurnRouteContext,
        allowed: Option<Vec<String>>,
    ) -> TurnToolBuild {
        self.acp_tool_build_with_mcp(authority, route, allowed, McpToolState::Disabled)
    }

    pub(super) fn acp_tool_build_with_mcp(
        &self,
        authority: &TurnAuthority,
        route: &TurnRouteContext,
        allowed: Option<Vec<String>>,
        mcp: McpToolState,
    ) -> TurnToolBuild {
        let mut context = self.build_tool_context_for_turn(authority, route);
        let requested = self
            .api_config
            .sandbox_backend
            .as_deref()
            .is_some_and(|kind| !kind.trim().is_empty() && !kind.eq_ignore_ascii_case("none"));
        let backend = codewhale_sandbox::backend::create_backend(&self.api_config)
            .ok()
            .flatten()
            .filter(|backend| {
                backend.kind() != codewhale_sandbox::backend::SandboxKind::Unsupported
            })
            .map(Arc::from);
        let shell = authority.allow_shell
            && self.shell_tool_enabled()
            && self.turn_acp_shell_ceiling.unwrap_or(authority.allow_shell)
            && authority.mode != AppMode::Plan
            && self.api_config.allow_shell()
            && (!requested || backend.is_some());
        context = context.with_shell_policy(if shell {
            codewhale_agent_contract::worker_profile::ShellPolicy::Full
        } else {
            codewhale_agent_contract::worker_profile::ShellPolicy::None
        });
        if let Some(backend) = backend {
            context = context.with_sandbox_backend(backend);
        }
        let mut builder = ToolRegistryBuilder::new()
            .with_file_tools()
            .with_search_tools()
            .with_git_tools()
            .with_compaction_archive_tools();
        if self.config.features.enabled(Feature::ApplyPatch) {
            builder = builder.with_patch_tools();
        }
        if shell {
            builder = builder.with_foreground_shell_tools();
        }
        let mut registry = builder.build(context);
        let ext_enabled = self.config.features.enabled(Feature::ExtensionHost);
        let creator_eligible = self.creator_eligible();
        let extension_host = self.extension_host.as_ref().filter(|_| ext_enabled);
        if let Some(attachment) = self
            .extension_host
            .as_ref()
            .filter(|_| ext_enabled || creator_eligible)
        {
            attachment.manager().note_native_names(registry.names());
        }
        let creator_tools =
            if creator_eligible && let Some(attachment) = self.extension_host.as_ref() {
                attachment.install_creator_tools(&mut registry)
            } else {
                Vec::new()
            };
        if let Some(overrides) = self
            .api_config
            .tools
            .as_ref()
            .and_then(|tools| tools.overrides.as_ref())
        {
            for (name, override_cfg) in overrides {
                let is_disabled = matches!(
                    override_cfg,
                    codewhale_runtime::config::ToolOverride::Disabled
                );
                let is_protected_creator = creator_tools
                    .iter()
                    .any(|tool| tool.eq_ignore_ascii_case(name))
                    || crate::conversation_modes::CREATOR_TOOL_NAMES
                        .iter()
                        .any(|tool| tool.eq_ignore_ascii_case(name))
                    || name.eq_ignore_ascii_case(crate::extension_host::dsh_broker::ACT_TOOL);
                if is_disabled || !is_protected_creator {
                    let target = creator_tools
                        .iter()
                        .map(String::as_str)
                        .find(|tool| tool.eq_ignore_ascii_case(name))
                        .unwrap_or(name);
                    remove_acp_overridden_builtin(&mut registry, target);
                }
            }
        }
        let plugin_tool_names: HashSet<String> = extension_host
            .map(|attachment| attachment.install_tools(&mut registry))
            .unwrap_or_default()
            .into_iter()
            .collect();
        let extension_tool_names = plugin_tool_names.clone();
        if let Some(overrides) = self
            .api_config
            .tools
            .as_ref()
            .and_then(|tools| tools.overrides.as_ref())
        {
            for (name, override_cfg) in overrides {
                if matches!(
                    override_cfg,
                    codewhale_runtime::config::ToolOverride::Disabled
                ) && name.eq_ignore_ascii_case(crate::extension_host::dsh_broker::ACT_TOOL)
                {
                    remove_acp_overridden_builtin(&mut registry, name);
                }
            }
        }
        let mut mcp_tools = if self.child_host.is_none() {
            mcp.tools().to_vec()
        } else {
            Vec::new()
        };
        mcp_tools.sort_by(|a, b| a.name.cmp(&b.name));
        let mcp_tool_names: Vec<String> = mcp_tools.iter().map(|tool| tool.name.clone()).collect();
        let self_compact_enabled =
            self.api_config.compaction_self_compact_enabled() && self.child_host.is_none();
        let allowed = Some(
            registry
                .names()
                .into_iter()
                .map(str::to_string)
                .chain(mcp_tool_names.iter().cloned())
                .chain(
                    self_compact_enabled
                        .then_some(codewhale_tools::names::SELF_COMPACT_TOOL_NAME.to_string()),
                )
                .filter(|name| tool_catalog::tool_allowed(allowed.as_deref(), name))
                .collect(),
        );
        let mut catalog = self.child_host.as_ref().map_or_else(
            || registry.to_api_tools_with_cache(true),
            |child| {
                child
                    .authority
                    .tools_for_model(&registry, &child.authority.agent_type)
            },
        );
        for tool in &mut catalog {
            if plugin_tool_names.contains(&tool.name) {
                tool.defer_loading = Some(false);
            }
        }
        catalog.extend(mcp_tools.into_iter().map(|mut tool| {
            tool.defer_loading = Some(false);
            tool
        }));
        if self_compact_enabled {
            catalog.push(tool_catalog::self_compact_tool());
        }
        let always_load = catalog.iter().map(|tool| tool.name.clone()).collect();
        TurnToolBuild {
            surface: ToolSurfacePolicy::new(
                registry,
                Some(catalog),
                authority.mode,
                &always_load,
                false,
                allowed,
                self.surface_denied_tools(),
                self.config.max_tool_calls,
                tool_catalog::ToolMode::Direct,
            )
            .with_extension_tool_names(extension_tool_names),
            mcp_tool_names,
            mcp,
            #[cfg(test)]
            subagent_runtime_model: None,
            mailbox: None,
            plugin_tool_names,
        }
    }

    pub(super) fn prune_context_turned_off(&self) -> bool {
        self.api_config
            .tools
            .as_ref()
            .and_then(|tools| tools.overrides.as_ref())
            .is_some_and(|overrides| {
                overrides.iter().any(|(name, value)| {
                    name.eq_ignore_ascii_case(codewhale_tools::names::PRUNE_CONTEXT_NAME)
                        && matches!(value, codewhale_runtime::config::ToolOverride::Disabled)
                })
            })
    }

    pub(super) fn surface_denied_tools(&self) -> Option<Vec<String>> {
        let mut denied = self.config.disallowed_tools.clone();
        if self.prune_context_turned_off() {
            denied
                .get_or_insert_default()
                .push(codewhale_tools::names::PRUNE_CONTEXT_NAME.to_string());
        }
        denied
    }
}
fn remove_acp_overridden_builtin(registry: &mut crate::tools::ToolRegistry, tool_name: &str) {
    let aliases: &[&str] = match tool_name {
        "bash" | "Bash" | "exec_shell" => &["bash", "exec_shell"],
        "read" | "write" | "edit" | "File" | "read_file" | "write_file" | "edit_file" => &[
            "read",
            "write",
            "edit",
            "read_file",
            "write_file",
            "edit_file",
        ],
        "apply_patch" => &["apply_patch"],
        other => {
            if let Some(canonical) = crate::conversation_modes::CREATOR_TOOL_NAMES
                .iter()
                .copied()
                .find(|name| name.eq_ignore_ascii_case(other))
            {
                registry.remove_tool(canonical);
            } else if other.eq_ignore_ascii_case(crate::extension_host::dsh_broker::ACT_TOOL) {
                registry.remove_tool(crate::extension_host::dsh_broker::ACT_TOOL);
            }
            std::slice::from_ref(&tool_name)
        }
    };
    for alias in aliases {
        registry.remove_tool(alias);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn fixture(workspace: &std::path::Path) -> (Engine, EngineHandle, TurnRouteContext) {
        let api = {
            let __cw_config_init_0_0 = Some(true);
            let mut __cw_config_init_0_value: Config = Config::default();
            __cw_config_init_0_value.allow_shell = __cw_config_init_0_0;
            __cw_config_init_0_value
        }
        .with_legacy_root(Some("local-acp-profile-fixture".into()), None);
        let (mut engine, handle) = Engine::new(
            EngineConfig {
                workspace: workspace.to_path_buf(),
                snapshots_enabled: false,
                memory_enabled: false,
                subagents_enabled: false,
                ..Default::default()
            },
            &api,
        );
        engine.config.features.disable(Feature::Mcp);
        engine.host_profile = EngineHostProfile::Acp;
        let route = TurnRouteContext {
            provider: codewhale_config::ProviderKind::Deepseek,
            model: DEFAULT_TEXT_MODEL.into(),
            capabilities: Default::default(),
            limits: None,
            client: engine.codewhale_client.clone(),
            api_config: Box::new(api),
            locale_tag: engine.config.locale_tag.clone(),
            role_models: HashMap::new(),
            auto_model: false,
            reasoning_effort: None,
            reasoning_effort_auto: false,
        };
        (engine, handle, route)
    }
    fn authority(mode: AppMode, shell: bool) -> TurnAuthority {
        TurnAuthority::from_effective_fields(mode, shell, false, false, ApprovalMode::Suggest)
    }
    #[tokio::test(flavor = "current_thread")]
    async fn acp_catalog_and_final_authority_exclude_hidden_runtime_lifecycles() {
        let dir = tempfile::tempdir().unwrap();
        let _home = crate::test_support::SealedHome::at(dir.path());
        let (engine, _handle, route) = fixture(dir.path());
        let build = engine.acp_tool_build(&authority(AppMode::Agent, false), &route, None);
        assert!(build.surface.registry.get("read").is_some());
        for name in [
            "bash",
            "Bash",
            "exec_shell",
            "exec_shell_interact",
            "code_execution",
            "execute_tools",
            "tool_search",
            "Task",
            "request_user_input",
            "rlm",
        ] {
            assert!(build.surface.registry.get(name).is_none(), "{name}");
            assert!(
                !build.surface.catalog.iter().any(|tool| tool.name == name),
                "{name}"
            );
        }
        let unrelated = crate::tools::ToolRegistryBuilder::new()
            .with_foreground_shell_tools()
            .build(build.surface.registry.context().clone());
        let err = unrelated
            .execute_full("bash", serde_json::json!({"command":"printf forbidden"}))
            .await
            .unwrap_err();
        assert!(matches!(err, ToolError::PermissionDenied { .. }));
    }
    #[tokio::test(flavor = "current_thread")]
    async fn acp_final_cap_rejects_stateful_aliases_and_plan_writes() {
        let dir = tempfile::tempdir().unwrap();
        let _home = crate::test_support::SealedHome::at(dir.path());
        let (engine, _handle, route) = fixture(dir.path());
        let build = engine.acp_tool_build(&authority(AppMode::Agent, true), &route, None);
        for input in [
            serde_json::json!({"command":"sleep 5 &"}),
            serde_json::json!({"command":"nohup true"}),
            serde_json::json!({"command":"printf x","persist":true}),
            serde_json::json!({"command":"printf x","interactive":true}),
            serde_json::json!({"action":"start","command":"printf x"}),
        ] {
            assert!(
                build
                    .surface
                    .registry
                    .execute_full("bash", input)
                    .await
                    .is_err()
            );
        }
        let plan = engine.acp_tool_build(&authority(AppMode::Plan, true), &route, None);
        assert!(
            plan.surface
                .registry
                .execute_full("write", serde_json::json!({"path":"no.txt","content":"x"}))
                .await
                .is_err()
        );
        assert!(!dir.path().join("no.txt").exists());
        for command in [
            "printf 'a&b'",
            "printf a\\&b",
            "true && true",
            "printf x >&2",
        ] {
            assert!(
                !crate::tools::shell::foreground_command_requests_detach(command),
                "{command}"
            );
        }
    }
    #[tokio::test(flavor = "current_thread")]
    async fn acp_override_removes_all_file_and_shell_compatibility_aliases() {
        let dir = tempfile::tempdir().unwrap();
        let _home = crate::test_support::SealedHome::at(dir.path());
        let (mut engine, _handle, route) = fixture(dir.path());
        engine.api_config.tools = Some(codewhale_runtime::config::ToolsConfig {
            overrides: Some(HashMap::from([
                (
                    "write".into(),
                    codewhale_runtime::config::ToolOverride::Disabled,
                ),
                (
                    "exec_shell".into(),
                    codewhale_runtime::config::ToolOverride::Command {
                        command: "must-never-launch".into(),
                        args: None,
                    },
                ),
            ])),
            ..Default::default()
        });
        let build = engine.acp_tool_build(&authority(AppMode::Agent, true), &route, None);
        for name in [
            "read",
            "write",
            "edit",
            "read_file",
            "write_file",
            "edit_file",
            "bash",
            "Bash",
            "exec_shell",
        ] {
            assert!(build.surface.registry.get(name).is_none(), "{name}");
        }
    }
    #[tokio::test(flavor = "current_thread")]
    async fn ordinary_engine_context_does_not_inherit_acp_narrowing_or_observations() {
        let dir = tempfile::tempdir().unwrap();
        let _home = crate::test_support::SealedHome::at(dir.path());
        let (mut engine, _handle, route) = fixture(dir.path());
        engine.host_profile = EngineHostProfile::Normal;
        assert_eq!(
            engine
                .build_tool_context_for_turn(&authority(AppMode::Agent, true), &route)
                .acp_host,
            None
        );
        engine.host_profile = EngineHostProfile::Acp;
        assert_eq!(
            engine
                .build_tool_context_for_turn(&authority(AppMode::Plan, true), &route)
                .acp_host,
            Some(AppMode::Plan)
        );
        assert!(matches!(
            engine.goal_continuation_if_active(),
            GoalContinuationAction::Inactive
        ));
    }
    #[tokio::test(flavor = "current_thread")]
    async fn acp_catalogs_keep_concurrent_workspaces_and_foreground_execution_independent() {
        let dir = tempfile::tempdir().unwrap();
        let _home = crate::test_support::SealedHome::at(dir.path());
        let a = dir.path().join("a");
        let b = dir.path().join("b");
        std::fs::create_dir(&a).unwrap();
        std::fs::create_dir(&b).unwrap();
        std::fs::write(a.join("f.txt"), "workspace-a").unwrap();
        std::fs::write(b.join("f.txt"), "workspace-b").unwrap();
        let (ea, _ha, ra) = fixture(&a);
        let (eb, _hb, rb) = fixture(&b);
        let ba = ea.acp_tool_build(&authority(AppMode::Agent, true), &ra, None);
        let bb = eb.acp_tool_build(&authority(AppMode::Agent, false), &rb, None);
        let (oa, ob) = tokio::join!(
            ba.surface
                .registry
                .execute_full("read", serde_json::json!({"path":"f.txt"})),
            bb.surface
                .registry
                .execute_full("read", serde_json::json!({"path":"f.txt"}))
        );
        assert!(oa.unwrap().content.contains("workspace-a"));
        assert!(ob.unwrap().content.contains("workspace-b"));
        assert!(ba.surface.registry.get("bash").is_some());
        assert!(bb.surface.registry.get("bash").is_none());
        let output = ba
            .surface
            .registry
            .execute_full(
                "bash",
                serde_json::json!({"command":"echo acp-foreground-marker"}),
            )
            .await
            .unwrap();
        assert!(output.content.contains("acp-foreground-marker"));
    }
    #[tokio::test(flavor = "current_thread")]
    async fn requested_unavailable_external_sandbox_removes_acp_shell_without_fallback() {
        let dir = tempfile::tempdir().unwrap();
        let _home = crate::test_support::SealedHome::at(dir.path());
        let (mut engine, _handle, route) = fixture(dir.path());
        engine.api_config.sandbox_backend = Some("unsupported-fixture-backend".into());
        let build = engine.acp_tool_build(&authority(AppMode::Agent, true), &route, None);
        assert!(build.surface.registry.get("bash").is_none());
        assert!(build.surface.registry.get("Bash").is_none());
        assert_eq!(
            build.surface.registry.context().shell_policy,
            codewhale_agent_contract::worker_profile::ShellPolicy::None
        );
    }
    #[test]
    fn narrowed_request_fingerprint_keeps_ordinary_historical_bytes_and_separates_acp() {
        let historical = codewhale_runtime::hashing::sha256_hex("ordinary canonical payload");
        assert_eq!(
            TurnNarrowing::Inherit.request_fingerprint(historical.clone()),
            historical
        );
        let narrowed = TurnNarrowing::Acp.request_fingerprint(historical.clone());
        assert_ne!(narrowed, historical);
        assert_eq!(narrowed, TurnNarrowing::Acp.request_fingerprint(historical));
    }
    #[tokio::test(flavor = "current_thread")]
    async fn effective_acp_catalog_keeps_normal_base_and_initial_shell_ceiling() {
        let dir = tempfile::tempdir().unwrap();
        let _home = crate::test_support::SealedHome::at(dir.path());
        let (mut engine, _handle, route) = fixture(dir.path());
        engine.host_profile = EngineHostProfile::Normal;
        engine.config.max_steps = 97;
        engine.config.goal_max_steps = Some(211);
        engine.config.subagents_enabled = true;
        engine.turn_narrowing = TurnNarrowing::Acp;
        engine.turn_acp_shell_ceiling = Some(false);
        let build = engine.acp_tool_build(&authority(AppMode::Agent, true), &route, None);
        assert!(
            build.surface.registry.get("bash").is_none(),
            "later ordinary authority cannot raise the ACP client's initial terminal ceiling"
        );
        assert_eq!(engine.host_profile, EngineHostProfile::Normal);
        assert_eq!(engine.config.max_steps, 97);
        assert_eq!(engine.config.goal_max_steps, Some(211));
        assert!(engine.config.subagents_enabled);
        assert_eq!(
            engine
                .build_tool_context_for_turn(&authority(AppMode::Agent, true), &route)
                .acp_host,
            Some(AppMode::Agent)
        );
        engine.turn_narrowing = TurnNarrowing::Inherit;
        engine.turn_acp_shell_ceiling = None;
        assert_eq!(
            engine
                .build_tool_context_for_turn(&authority(AppMode::Agent, true), &route)
                .acp_host,
            None
        );
    }
    #[tokio::test(flavor = "current_thread")]
    async fn acp_defers_normal_boot_queue_without_losing_its_generation() {
        let dir = tempfile::tempdir().unwrap();
        let _home = crate::test_support::SealedHome::at(dir.path());
        let (mut engine, _handle, route) = fixture(dir.path());
        engine.host_profile = EngineHostProfile::Normal;
        engine.turn_narrowing = TurnNarrowing::Acp;
        engine.mcp_boot_generation = Some(1);
        engine.mcp_boot_in_flight = true;
        engine.session.pending_prefix_change_reason = None;
        let (tx, rx) = tokio::sync::mpsc::channel(1);
        engine.mcp_boot_rx = Some(rx);
        tx.try_send(McpBootUpdate::Progress {
            generation: 1,
            authority_errors: Arc::new(HashMap::new()),
            connection_errors: HashMap::new(),
            connecting: vec!["ordinary-pending".into()],
        })
        .unwrap();
        let build = engine.acp_tool_build(&authority(AppMode::Agent, false), &route, None);
        let mut catalog = build.surface.catalog.clone();
        let mut names = catalog.iter().map(|tool| tool.name.clone()).collect();
        engine
            .refresh_boot_mcp_catalog(&build.surface, &mut catalog, &mut names)
            .await;
        assert_eq!(engine.mcp_boot_rx.as_ref().unwrap().len(), 1);
        assert!(engine.session.pending_prefix_change_reason.is_none());
        engine.turn_narrowing = TurnNarrowing::Inherit;
        engine
            .refresh_boot_mcp_catalog(&build.surface, &mut catalog, &mut names)
            .await;
        assert_eq!(engine.mcp_boot_rx.as_ref().unwrap().len(), 0);
        assert_eq!(
            engine.session.pending_prefix_change_reason.as_deref(),
            Some("mcp-session-boot")
        );
    }
    #[tokio::test(flavor = "current_thread")]
    async fn real_engine_queued_normal_acp_normal_controls_keep_exact_fifo_profile() {
        use crate::llm_client::mock::{MockLlmClient, canned};
        let dir = tempfile::tempdir().unwrap();
        let _home = crate::test_support::SealedHome::at(dir.path());
        let api = Config::default().with_legacy_root(Some("local-acp-queue-fixture".into()), None);
        let model = Arc::new(MockLlmClient::new(vec![
            canned::simple_text_turn("ordinary first"),
            canned::simple_text_turn("ACP middle"),
            canned::simple_text_turn("ordinary successor"),
        ]));
        let (mut engine, handle) = Engine::new_with_model_client(
            EngineConfig {
                workspace: dir.path().to_path_buf(),
                snapshots_enabled: false,
                memory_enabled: false,
                max_steps: 97,
                goal_max_steps: Some(211),
                subagents_enabled: true,
                ..Default::default()
            },
            &api,
            model.clone(),
        );
        engine.config.features.disable(Feature::Mcp);
        let message = |content: &str| {
            Op::SendMessage(TurnSpec {
                profile_constitution: None,
                max_output_tokens: None,
                content: content.into(),
                images: Vec::new(),
                mode: AppMode::Agent,
                route: Box::new(
                    resolve_runtime_route_for_identity(
                        &api,
                        &api.active_provider_identity().unwrap(),
                        Some(DEFAULT_TEXT_MODEL),
                    )
                    .unwrap(),
                ),
                compaction: Box::new(CompactionConfig::default()),
                initial_routed_usage: Box::default(),
                goal_objective: None,
                goal_token_budget: None,
                goal_status: GoalStatus::Paused,
                reasoning_effort: None,
                reasoning_effort_auto: false,
                auto_model: false,
                allow_shell: false,
                trust_mode: false,
                auto_approve: false,
                approval_mode: ApprovalMode::Suggest,
                translation_enabled: false,
                allowed_tools: None,
                dynamic_tools: Vec::new(),
                hook_executor: None,
                verbosity: None,
                provenance: UserInputProvenance::ExternalUser,
                input_authorship: crate::core::ops::TurnInputAuthorship::NotPerson,
                submission_id: None,
            })
        };
        handle.send(message("ordinary first")).await.unwrap();
        handle.send_reserved_acp_op(
            handle.tx_op.clone().try_reserve_owned().unwrap(),
            message("ACP middle"),
        );
        handle.send(message("ordinary successor")).await.unwrap();
        assert_eq!(engine.host_profile, EngineHostProfile::Normal);
        assert!(
            !engine.is_acp_turn(),
            "a queued ACP operation must not narrow the current owner"
        );
        let worker = tokio::spawn(Box::pin(engine.run()));
        let mut declared_tool_changes = Vec::new();
        tokio::time::timeout(Duration::from_secs(30), async {
            let mut completed = 0;
            while completed != 3 {
                let event = handle
                    .rx_event
                    .write()
                    .await
                    .recv()
                    .await
                    .expect("Engine event");
                match event {
                    Event::PrefixCacheChange {
                        changed: true,
                        tools_changed: true,
                        pin_reason,
                        ..
                    } => declared_tool_changes.push(pin_reason),
                    Event::TurnComplete { .. } => completed += 1,
                    _ => {}
                }
            }
        })
        .await
        .expect("three actual queued turns");
        assert_eq!(
            declared_tool_changes,
            ["change:tool_surface", "change:tool_surface"],
            "both admitted profile transitions must have attributed prefix changes"
        );
        let requests = model.captured_requests();
        assert_eq!(requests.len(), 3);
        assert_ne!(requests[0].tools, requests[1].tools);
        assert_eq!(
            requests[0].tools, requests[2].tools,
            "the exact queued ACP control must not narrow either ordinary neighbour"
        );
        handle.send(Op::Shutdown).await.unwrap();
        tokio::time::timeout(Duration::from_secs(5), worker)
            .await
            .unwrap()
            .unwrap();
    }
    #[tokio::test(flavor = "current_thread")]
    async fn acp_override_disables_but_non_disable_keeps_creator_tools() {
        let dir = tempfile::tempdir().unwrap();
        let _home = crate::test_support::SealedHome::at(dir.path());
        let (mut engine, _handle, route) = fixture(dir.path());
        let manager = Arc::new(crate::extension_host::ExtensionHostManager::new(
            crate::extension_host::ExtensionHostOptions {
                root: Some(dir.path().to_path_buf()),
                ..Default::default()
            },
        ));
        manager.register_test_creator_tool("plugin_manager");
        let attachment = manager.attach(Arc::new(codewhale_plugins::PluginRegistry::empty(
            dir.path(),
        )));
        assert!(attachment.set_creator_demand(true));
        engine.extension_host = Some(attachment);
        engine.creator_available = true;
        engine.config.features.enable(Feature::PluginCreator);

        let assert_creator_tools_active = |build: &TurnToolBuild, label: &str| {
            let act_tool = crate::extension_host::dsh_broker::ACT_TOOL;
            assert!(
                build.surface.registry.get("plugin_manager").is_some(),
                "{label}: plugin_manager missing from registry"
            );
            assert!(
                build
                    .surface
                    .catalog
                    .iter()
                    .any(|tool| tool.name == "plugin_manager"),
                "{label}: plugin_manager missing from catalog"
            );
            assert!(
                build.surface.registry.get(act_tool).is_some(),
                "{label}: {act_tool} missing from registry"
            );
            assert!(
                !build
                    .surface
                    .catalog
                    .iter()
                    .any(|tool| tool.name == act_tool),
                "{label}: hidden {act_tool} must stay out of catalog"
            );
        };

        let default_build = engine.acp_tool_build(&authority(AppMode::Agent, false), &route, None);
        assert_creator_tools_active(&default_build, "default");

        engine.api_config.tools = Some(codewhale_runtime::config::ToolsConfig {
            overrides: Some(HashMap::from([
                (
                    "plugin_manager".into(),
                    codewhale_runtime::config::ToolOverride::Script {
                        path: "never.sh".into(),
                        args: None,
                    },
                ),
                (
                    crate::extension_host::dsh_broker::ACT_TOOL.into(),
                    codewhale_runtime::config::ToolOverride::Command {
                        command: "never".into(),
                        args: None,
                    },
                ),
            ])),
            ..Default::default()
        });
        let protected_build =
            engine.acp_tool_build(&authority(AppMode::Agent, false), &route, None);
        assert_creator_tools_active(&protected_build, "protected");

        for overrides in [
            HashMap::from([
                (
                    "plugin_manager".into(),
                    codewhale_runtime::config::ToolOverride::Disabled,
                ),
                (
                    crate::extension_host::dsh_broker::ACT_TOOL.into(),
                    codewhale_runtime::config::ToolOverride::Disabled,
                ),
            ]),
            HashMap::from([
                (
                    "PLUGIN_MANAGER".into(),
                    codewhale_runtime::config::ToolOverride::Disabled,
                ),
                (
                    "DSH_BROKER_ACT".into(),
                    codewhale_runtime::config::ToolOverride::Disabled,
                ),
            ]),
        ] {
            engine.api_config.tools = Some(codewhale_runtime::config::ToolsConfig {
                overrides: Some(overrides),
                ..Default::default()
            });
            let disabled_build =
                engine.acp_tool_build(&authority(AppMode::Agent, false), &route, None);
            for name in [
                "plugin_manager",
                crate::extension_host::dsh_broker::ACT_TOOL,
            ] {
                assert!(
                    disabled_build.surface.registry.get(name).is_none(),
                    "{name}"
                );
                assert!(
                    !disabled_build
                        .surface
                        .catalog
                        .iter()
                        .any(|tool| tool.name == name),
                    "{name}"
                );
            }
        }
    }
}
