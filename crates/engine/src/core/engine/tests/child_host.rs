//! Actual Engine admission/registry contracts for captured child authority.
use super::*;
use crate::tools::subagent::engine::ChildAuthority;
use anyhow::anyhow;

fn fixture(
    workspace: &Path,
    scope: Option<Vec<String>>,
) -> (Engine, EngineHandle, Arc<ChildAuthority>, TurnRouteContext) {
    let api = {
        let __cw_config_init_0_0 = Some(true);
        let mut __cw_config_init_0_value: Config = Default::default();
        __cw_config_init_0_value.allow_shell = __cw_config_init_0_0;
        __cw_config_init_0_value
    }
    .with_legacy_root(Some("child-local-fixture".into()), None);
    let (mut parent, _parent_handle) = Engine::new(
        EngineConfig {
            workspace: workspace.into(),
            session_id: Some("origin-session".into()),
            allow_shell: true,
            snapshots_enabled: false,
            memory_enabled: false,
            ..Default::default()
        },
        &api,
    );
    parent.config.features.disable(Feature::Mcp);
    let route = TurnRouteContext {
        provider: ProviderKind::Deepseek,
        model: DEFAULT_TEXT_MODEL.into(),
        capabilities: Default::default(),
        limits: None,
        client: parent.codewhale_client.clone(),
        api_config: Box::new(api.clone()),
        locale_tag: parent.config.locale_tag.clone(),
        role_models: HashMap::new(),
        auto_model: false,
        reasoning_effort: None,
        reasoning_effort_auto: false,
    };
    let policy = TurnAuthority::from_effective_fields(
        AppMode::Agent,
        true,
        false,
        false,
        ApprovalMode::Suggest,
    );
    let context = parent.build_tool_context_for_turn(&policy, &route);
    let runtime = SubAgentRuntime::new(
        parent.codewhale_client.clone().unwrap(),
        DEFAULT_TEXT_MODEL.into(),
        context,
        true,
        None,
        parent.subagent_manager.clone(),
    )
    .with_api_config(api.clone())
    .with_approval_receipt_store(parent.approval_receipt_store.clone());
    let authority = ChildAuthority::capture(
        runtime,
        FleetRole::Scout,
        "child-a".into(),
        "inspect".into(),
        scope,
    );
    let (engine, handle) = Engine::new_child_admitted(
        EngineConfig {
            workspace: workspace.into(),
            model: DEFAULT_TEXT_MODEL.into(),
            ..Default::default()
        },
        &api,
        authority.clone(),
        SystemPrompt::Text("captured child role".into()),
        None,
    )
    .unwrap();
    (engine, handle, authority, route)
}
fn admitted_child(workspace: &Path, api: &Config, authority: Arc<ChildAuthority>) -> Engine {
    Engine::new_child_admitted(
        EngineConfig {
            workspace: workspace.into(),
            model: DEFAULT_TEXT_MODEL.into(),
            search_third_party: api.search.as_ref().and_then(|search| search.third_party),
            search_consent_implied: api.search_consent_implied(),
            ..Default::default()
        },
        api,
        authority,
        SystemPrompt::Text("captured child role".into()),
        None,
    )
    .unwrap()
    .0
}

#[tokio::test(flavor = "current_thread")]
async fn child_constructor_reuses_captured_manager_services_namespace_and_live_authority() {
    let dir = tempdir().unwrap();
    let _home = crate::test_support::SealedHome::at(dir.path());
    let (engine, _handle, authority, route) = fixture(dir.path(), None);
    assert!(Arc::ptr_eq(
        &engine.subagent_manager,
        &authority.runtime.manager
    ));
    assert!(Arc::ptr_eq(
        &engine.shell_manager,
        &authority.runtime.context.shell_manager
    ));
    assert!(Arc::ptr_eq(
        &engine.file_read_tracker,
        &authority.runtime.context.file_read_tracker
    ));
    assert_eq!(engine.session.id, "origin-session");
    assert_eq!(engine.host_profile, EngineHostProfile::Child);
    assert!(!Arc::ptr_eq(
        &engine.live_runtime_authority,
        &authority
            .runtime
            .context
            .live_posture
            .as_ref()
            .unwrap()
            .state
    ));
    let context = engine.build_tool_context_for_turn(
        &TurnAuthority::from_effective_fields(
            AppMode::Agent,
            true,
            false,
            true,
            ApprovalMode::Auto,
        ),
        &route,
    );
    assert!(Arc::ptr_eq(
        &context.live_posture.as_ref().unwrap().state,
        &authority
            .runtime
            .context
            .live_posture
            .as_ref()
            .unwrap()
            .state,
    ));
    assert!(!engine.scratch_available());
    assert!(context.scratch_session.is_none());
    assert_eq!(context.owner_agent_id.as_deref(), Some("child-a"));
    assert_eq!(context.state_namespace, "origin-session");
    assert_eq!(context.shell_policy, authority.grant.shell_policy());
    let id = engine.new_tool_execution_id();
    assert!(uuid::Uuid::parse_str(id.strip_prefix("agent:child-a:approval:").unwrap()).is_ok());
}

#[tokio::test(flavor = "current_thread")]
async fn child_ceiling_filters_acp_foreground_catalog_without_optional_allow_list() {
    let dir = tempdir().unwrap();
    let _home = crate::test_support::SealedHome::at(dir.path());
    let (engine, _handle, _authority, route) = fixture(dir.path(), Some(vec!["read".into()]));
    let build = engine.acp_tool_build(
        &TurnAuthority::from_effective_fields(
            AppMode::Agent,
            true,
            false,
            true,
            ApprovalMode::Auto,
        ),
        &route,
        None,
    );
    assert!(build.surface.catalog.iter().any(|tool| tool.name == "read"));
    assert!(
        !build
            .surface
            .catalog
            .iter()
            .any(|tool| tool.name == "write")
    );
    assert!(
        !build
            .surface
            .catalog
            .iter()
            .any(|tool| tool.name == "agent")
    );
    let error = build
        .surface
        .registry
        .execute_full(
            "write",
            json!({"path":"blocked.txt","content":"must not write"}),
        )
        .await
        .unwrap_err();
    assert!(matches!(error, ToolError::PermissionDenied { .. }));
    assert!(!dir.path().join("blocked.txt").exists());
}

#[tokio::test(flavor = "current_thread")]
async fn child_shell_feature_flag_removes_shell_without_removing_write_tools() {
    let dir = tempdir().unwrap();
    let _home = crate::test_support::SealedHome::at(dir.path());
    let (_parent, _parent_handle, captured, _route) = fixture(dir.path(), None);
    let mut runtime = captured.runtime.clone();
    runtime.context.features.disable(Feature::ShellTool);
    let authority = ChildAuthority::capture(
        runtime,
        FleetRole::Worker,
        "child-no-shell".into(),
        "worker".into(),
        None,
    );
    assert_eq!(
        authority.grant.files,
        codewhale_agent_contract::worker_profile::FileGrant::Write
    );
    assert_eq!(
        authority.grant.shell,
        codewhale_agent_contract::worker_profile::ShellGrant::None
    );
    let api = authority.runtime.api_config.as_deref().unwrap().clone();
    let (child, _child_handle) = Engine::new_child_admitted(
        EngineConfig {
            workspace: dir.path().into(),
            model: DEFAULT_TEXT_MODEL.into(),
            ..Default::default()
        },
        &api,
        authority,
        SystemPrompt::Text("captured child role".into()),
        None,
    )
    .unwrap();
    let context = child.build_tool_context(AppMode::Agent, false);
    assert_eq!(
        context.shell_policy,
        codewhale_agent_contract::worker_profile::ShellPolicy::None
    );
    assert!(!context.features.enabled(Feature::ShellTool));
    let registry = child
        .build_turn_tool_registry_builder(AppMode::Agent, child.config.todos.clone())
        .build(context);
    for name in ["bash", "Bash", "exec_shell", "task_shell_wait"] {
        assert!(!registry.contains(name), "{name}");
    }
    assert!(registry.contains("write"));
    assert!(registry.contains("write_file"));
}

#[tokio::test(flavor = "current_thread")]
async fn child_receives_interactive_tools_only_when_its_tools_list_names_them() {
    let dir = tempdir().unwrap();
    let _home = crate::test_support::SealedHome::at(dir.path());
    let (_parent, _parent_handle, captured, _route) = fixture(dir.path(), None);
    let capture = |owner: &str, scope: Option<Vec<String>>| {
        ChildAuthority::capture(
            captured.runtime.clone(),
            FleetRole::Worker,
            owner.into(),
            "worker".into(),
            scope,
        )
    };
    let inherited = capture("child-inherited", None);
    let named = capture(
        "child-named",
        Some(vec!["read".into(), "request_user_input".into()]),
    );
    let api = inherited.runtime.api_config.as_deref().unwrap().clone();
    let child = admitted_child(dir.path(), &api, inherited.clone());
    let registry = child
        .build_turn_tool_registry_builder(AppMode::Agent, child.config.todos.clone())
        .build(child.build_tool_context(AppMode::Agent, false));
    assert!(registry.contains("request_user_input"));
    for name in codewhale_tools::names::INTERACTIVE_TOOL_NAMES {
        assert!(inherited.grant_blocks_tool(&registry, name), "{name}");
        let error = inherited
            .validate(&registry, name, &json!({}))
            .unwrap_err()
            .to_string();
        assert!(error.contains("waits for a person"), "{error}");
    }
    assert!(!inherited.grant_blocks_tool(&registry, "read"));
    assert!(!named.grant_blocks_tool(&registry, "request_user_input"));
    assert!(named.grant_blocks_tool(&registry, "request_plugin_install"));
}

#[tokio::test(flavor = "current_thread")]
async fn child_approval_wait_is_bounded_by_the_sixty_second_limit() {
    use crate::tools::subagent::engine::CHILD_APPROVAL_TIMEOUT;
    use std::time::Duration;
    assert_eq!(CHILD_APPROVAL_TIMEOUT, Duration::from_secs(60));
    let dir = tempdir().unwrap();
    let _home = crate::test_support::SealedHome::at(dir.path());
    let (mut child, _handle, authority, _route) = fixture(dir.path(), None);
    assert_eq!(
        child.effective_approval_timeout(),
        Some(CHILD_APPROVAL_TIMEOUT)
    );
    for (configured, expected) in [(5, 5), (600, 60)] {
        let mut api = authority.runtime.api_config.as_deref().unwrap().clone();
        api.approval = Some(codewhale_runtime::config::ApprovalConfig {
            timeout_seconds: Some(configured),
            ..Default::default()
        });
        child.api_config = api;
        assert_eq!(
            child.effective_approval_timeout(),
            Some(Duration::from_secs(expected))
        );
    }
    let (parent, _parent_handle) = Engine::new(
        EngineConfig {
            workspace: dir.path().into(),
            ..Default::default()
        },
        &Config::default(),
    );
    assert_eq!(parent.effective_approval_timeout(), None);
}

#[tokio::test(flavor = "current_thread")]
async fn child_engine_gets_no_mcp_tools_from_the_acp_tool_build() {
    let dir = tempdir().unwrap();
    let _home = crate::test_support::SealedHome::at(dir.path());
    let (child, _handle, _authority, route) = fixture(dir.path(), None);
    let (mut root, _root_handle) = Engine::new(
        EngineConfig {
            workspace: dir.path().into(),
            snapshots_enabled: false,
            memory_enabled: false,
            ..Default::default()
        },
        &route.api_config,
    );
    root.host_profile = EngineHostProfile::Acp;
    let authority =
        TurnAuthority::from_effective_fields(AppMode::Agent, true, false, true, ApprovalMode::Auto);
    let live = || McpToolState::Live {
        tools: vec![api_tool("mcp_fixture_echo")],
        server_count: 1,
    };
    let offered = root.acp_tool_build_with_mcp(&authority, &route, None, live());
    assert_eq!(offered.mcp_tool_names, ["mcp_fixture_echo"]);
    assert!(
        offered
            .surface
            .catalog
            .iter()
            .any(|tool| tool.name == "mcp_fixture_echo")
    );
    assert!(offered.surface.passes_allow_list("mcp_fixture_echo"));
    let build = child.acp_tool_build_with_mcp(&authority, &route, None, live());
    assert!(build.mcp_tool_names.is_empty());
    assert!(
        !build
            .surface
            .catalog
            .iter()
            .any(|tool| tool.name == "mcp_fixture_echo")
    );
    assert!(!build.surface.passes_allow_list("mcp_fixture_echo"));
}

#[tokio::test(flavor = "current_thread")]
async fn child_registry_rejects_context_override_identity_before_tool_effect() {
    let dir = tempdir().unwrap();
    let _home = crate::test_support::SealedHome::at(dir.path());
    let (engine, _handle, _authority, route) = fixture(dir.path(), None);
    let build = engine.acp_tool_build(
        &TurnAuthority::from_effective_fields(
            AppMode::Agent,
            true,
            false,
            true,
            ApprovalMode::Auto,
        ),
        &route,
        None,
    );
    let override_context = build
        .surface
        .registry
        .context()
        .clone()
        .with_owner_agent("different-child", "different-child");
    let error = build
        .surface
        .registry
        .execute_rich_full_with_context(
            "write",
            json!({"path":"blocked.txt","content":"must not write"}),
            Some(&override_context),
            || panic!("refused child admission must not publish activity"),
        )
        .await
        .unwrap_err();
    assert!(error.to_string().contains("identity"));
    assert!(!dir.path().join("blocked.txt").exists());
}

#[tokio::test(flavor = "current_thread")]
async fn disabled_shell_tool_caps_agent_plan_and_worker_even_with_shell_allowed() {
    use codewhale_agent_contract::worker_profile::ShellPolicy;
    let dir = tempdir().unwrap();
    let _home = crate::test_support::SealedHome::at(dir.path());
    let api = Config::default().with_legacy_root(Some("shell-fixture".into()), None);
    let (mut parent, _handle) = Engine::new(
        EngineConfig {
            workspace: dir.path().into(),
            allow_shell: true,
            ..Default::default()
        },
        &api,
    );
    for enabled in [true, false] {
        if !enabled {
            parent.config.features.disable(Feature::ShellTool);
        }
        for mode in [AppMode::Agent, AppMode::Plan] {
            let mut context = parent.build_tool_context(mode, false);
            let mut registry = parent
                .build_turn_tool_registry_builder(mode, parent.config.todos.clone())
                .build(context.clone());
            assert_eq!(registry.contains("bash"), enabled);
            assert!(registry.contains("read"));
            if !enabled {
                context.set_shell_policy(ShellPolicy::Full);
                assert_eq!(context.shell_policy, ShellPolicy::None);
                assert!(!registry.contains("terminal_run"));
                assert!(!registry.contains("task_shell_wait"));
                let overrides = HashMap::from([(
                    "bash".into(),
                    codewhale_runtime::config::ToolOverride::Command {
                        command: "fixture".into(),
                        args: None,
                    },
                )]);
                let _ = registry.apply_overrides(&overrides, dir.path(), &Default::default());
                assert!(!registry.contains("bash"));
            }
        }
        let runtime = SubAgentRuntime::new(
            parent.codewhale_client.clone().unwrap(),
            DEFAULT_TEXT_MODEL.into(),
            parent.build_tool_context(AppMode::Agent, false),
            true,
            None,
            parent.subagent_manager.clone(),
        );
        let child = ChildAuthority::capture(
            runtime,
            FleetRole::Worker,
            "worker".into(),
            "inspect".into(),
            None,
        );
        assert_eq!(child.grant.shell_policy() != ShellPolicy::None, enabled);
    }
}

#[tokio::test(flavor = "current_thread")]
async fn child_shell_ceiling_survives_every_context_policy_setter() {
    let dir = tempdir().unwrap();
    let _home = crate::test_support::SealedHome::at(dir.path());
    let (_engine, _handle, authority, _route) = fixture(dir.path(), None);
    let ceiling = authority.grant.shell_policy();
    assert_ne!(
        ceiling,
        codewhale_agent_contract::worker_profile::ShellPolicy::Full
    );
    let mut context = authority
        .context()
        .with_shell_policy(codewhale_agent_contract::worker_profile::ShellPolicy::Full);
    assert_eq!(context.shell_policy, ceiling);
    context.set_shell_policy(codewhale_agent_contract::worker_profile::ShellPolicy::None);
    assert_eq!(
        context.shell_policy,
        codewhale_agent_contract::worker_profile::ShellPolicy::None
    );
    context.set_shell_policy(codewhale_agent_contract::worker_profile::ShellPolicy::Full);
    assert_eq!(context.shell_policy, ceiling);
}

#[tokio::test(flavor = "current_thread")]
async fn child_role_prompt_is_retained_by_the_existing_route_refresh_composer() {
    let dir = tempdir().unwrap();
    let _home = crate::test_support::SealedHome::at(dir.path());
    let (mut engine, _handle, _authority, _route) = fixture(dir.path(), None);
    engine.current_mode = AppMode::Plan;
    engine.refresh_system_prompt_with_reason("mode");
    match engine.session.system_prompt.as_ref().unwrap() {
        SystemPrompt::Text(text) => assert_eq!(text, "captured child role"),
        _ => panic!("fixture expected the captured role text"),
    }
    assert!(engine.host_managed_turns());
}
fn activate_fixture_control(engine: &mut Engine) -> u64 {
    let mut controls = engine.turn_controls.lock().unwrap();
    let control = controls.fresh();
    let id = control.id;
    controls.active = Some(control);
    id
}

#[tokio::test(flavor = "current_thread")]
async fn replacing_child_steer_drops_only_uncommitted_same_control_inputs() {
    let dir = tempdir().unwrap();
    let _home = crate::test_support::SealedHome::at(dir.path());
    let (mut engine, handle, _authority, _route) = fixture(dir.path(), None);
    let active = activate_fixture_control(&mut engine);
    let old = handle
        .reserve_steer()
        .await
        .unwrap()
        .send_with_outcome("superseded".into());
    // A future turn is retained, including its own exact original outcome.
    let future = {
        let mut controls = engine.turn_controls.lock().unwrap();
        let control = controls.fresh();
        let id = control.id;
        controls.pending.push_back(control);
        id
    };
    let (future_tx, mut future_rx) = tokio::sync::oneshot::channel();
    handle
        .tx_steer
        .send(handle::SteerInput {
            turn_id: Some(future),
            replace_pending: false,
            content: "future input".into(),
            images: Vec::new(),
            fleet_coordination: None,
            person_text: None,
            outcome: Some(future_tx),
            owner_steer: false,
        })
        .await
        .unwrap();
    let replacement = handle
        .reserve_steer()
        .await
        .unwrap()
        .send_replacing_with_outcome("current replacement".into());
    let pending = engine.next_turn_steer().unwrap();
    assert!(pending.replace_pending);
    assert_eq!(old.await.unwrap(), handle::SteerOutcome::Dropped);
    assert!(matches!(
        future_rx.try_recv(),
        Err(tokio::sync::oneshot::error::TryRecvError::Empty)
    ));
    assert_eq!(pending.commit(), "current replacement");
    assert_eq!(replacement.await.unwrap(), handle::SteerOutcome::Accepted);
    assert!(engine.next_turn_steer().is_none());
    assert_eq!(
        engine
            .turn_controls
            .lock()
            .unwrap()
            .active
            .as_ref()
            .unwrap()
            .id,
        active
    );
    {
        let mut controls = engine.turn_controls.lock().unwrap();
        controls.active = controls.pending.pop_front();
    }
    assert_eq!(engine.next_turn_steer().unwrap().commit(), "future input");
    assert_eq!(future_rx.await.unwrap(), handle::SteerOutcome::Accepted);
}

#[tokio::test(flavor = "current_thread")]
async fn replacing_child_steer_preserves_committed_history_and_drops_on_cancelled_claim() {
    let dir = tempdir().unwrap();
    let _home = crate::test_support::SealedHome::at(dir.path());
    let (mut engine, handle, _authority, _route) = fixture(dir.path(), None);
    activate_fixture_control(&mut engine);
    let original = handle
        .reserve_steer()
        .await
        .unwrap()
        .send_with_outcome("already committed".into());
    let text = engine.next_turn_steer().unwrap().commit();
    engine
        .add_session_message(engine.user_text_message_with_turn_metadata(text))
        .await;
    assert_eq!(original.await.unwrap(), handle::SteerOutcome::Accepted);
    let replaced = handle
        .reserve_steer()
        .await
        .unwrap()
        .send_replacing_with_outcome("new instruction".into());
    let claimed = engine.next_turn_steer().unwrap();
    handle.cancel();
    drop(claimed);
    assert_eq!(replaced.await.unwrap(), handle::SteerOutcome::Dropped);
    assert!(
        engine
            .session
            .messages
            .iter()
            .flat_map(|m| &m.content)
            .any(|b| matches!(b, ContentBlock::Text { text, .. } if text == "already committed"))
    );
}

#[tokio::test(flavor = "current_thread")]
async fn future_control_lookahead_stays_bounded_and_never_retargets_input() {
    let dir = tempdir().unwrap();
    let _home = crate::test_support::SealedHome::at(dir.path());
    let (mut engine, handle, _authority, _route) = fixture(dir.path(), None);
    activate_fixture_control(&mut engine);
    let future = {
        let mut controls = engine.turn_controls.lock().unwrap();
        let control = controls.fresh();
        let id = control.id;
        controls.pending.push_back(control);
        id
    };
    let cap = handle.tx_steer.max_capacity();
    for _ in 0..cap {
        handle
            .tx_steer
            .send(handle::SteerInput {
                turn_id: Some(future),
                replace_pending: false,
                content: "future only".into(),
                images: Vec::new(),
                fleet_coordination: None,
                person_text: None,
                outcome: None,
                owner_steer: false,
            })
            .await
            .unwrap();
    }
    assert!(engine.next_turn_steer().is_none());
    assert_eq!(engine.queued_steers.len(), cap);
    for _ in 0..cap {
        handle
            .tx_steer
            .send(handle::SteerInput {
                turn_id: Some(future),
                replace_pending: false,
                content: "also future".into(),
                images: Vec::new(),
                fleet_coordination: None,
                person_text: None,
                outcome: None,
                owner_steer: false,
            })
            .await
            .unwrap();
    }
    for _ in 0..3 {
        assert!(engine.next_turn_steer().is_none());
    }
    assert_eq!(engine.queued_steers.len(), cap);
    assert_eq!(engine.rx_steer.len(), cap);
    assert!(handle.tx_steer.try_reserve().is_err());
    handle.cancel();
    assert!(engine.cancel_token.is_cancelled());
    assert!(engine.session.messages.is_empty());
}
fn save_origin_session(workspace: &Path) {
    let sessions = crate::session_manager::SessionManager::default_location().unwrap();
    sessions
        .save_session(
            &crate::session_manager::create_saved_session_with_id_and_mode(
                "origin-session".to_string(),
                &[],
                DEFAULT_TEXT_MODEL,
                workspace,
                0,
                None,
                Some("agent"),
            ),
        )
        .unwrap();
}
async fn actor_fixture(
    workspace: &Path,
    scripts: Vec<Vec<StreamEvent>>,
    max_steps: u32,
) -> (
    Engine,
    EngineHandle,
    Arc<crate::tools::subagent::engine::ChildJob>,
    Arc<crate::llm_client::mock::MockLlmClient>,
) {
    let (_old_engine, _old_handle, authority, _route) =
        fixture(workspace, Some(vec!["read".into()]));
    actor_fixture_from_authority(workspace, authority, scripts, max_steps).await
}
async fn actor_fixture_from_authority(
    workspace: &Path,
    authority: Arc<ChildAuthority>,
    scripts: Vec<Vec<StreamEvent>>,
    max_steps: u32,
) -> (
    Engine,
    EngineHandle,
    Arc<crate::tools::subagent::engine::ChildJob>,
    Arc<crate::llm_client::mock::MockLlmClient>,
) {
    let (engine, handle, job, mock, _input_rx) =
        actor_fixture_with_input(workspace, authority, scripts, max_steps).await;
    (engine, handle, job, mock)
}
async fn actor_fixture_with_input(
    workspace: &Path,
    authority: Arc<ChildAuthority>,
    scripts: Vec<Vec<StreamEvent>>,
    max_steps: u32,
) -> (
    Engine,
    EngineHandle,
    Arc<crate::tools::subagent::engine::ChildJob>,
    Arc<crate::llm_client::mock::MockLlmClient>,
    tokio::sync::mpsc::UnboundedReceiver<crate::tools::subagent::SubAgentInput>,
) {
    let mut authority = authority.as_ref().clone();
    let input_rx = {
        let mut manager = authority.runtime.manager.write().await;
        let (agent_id, input_rx) =
            manager.insert_test_running_agent_with_input("core-child", workspace);
        authority.owner_agent_id = agent_id;
        manager.assign_test_session_owner(&authority.owner_agent_id, "origin-session");
        input_rx
    };
    let api = authority.runtime.api_config.as_deref().unwrap().clone();
    let authority = Arc::new(authority);
    let job = crate::tools::subagent::engine::ChildJob::admitted(
        authority.clone(),
        crate::tools::subagent::SubAgentAssignment {
            objective: "inspect evidence".into(),
            role: None,
            native_preset: None,
        },
        Instant::now(),
        max_steps,
        false,
        None,
    )
    .await
    .unwrap();
    let (mut engine, handle) = Engine::new_child_admitted(
        EngineConfig {
            workspace: workspace.into(),
            model: DEFAULT_TEXT_MODEL.into(),
            max_steps: job.max_steps,
            ..Default::default()
        },
        &api,
        authority,
        SystemPrompt::Text("inspect evidence".into()),
        None,
    )
    .unwrap();
    let mock = Arc::new(
        crate::llm_client::mock::MockLlmClient::new(scripts).with_model(DEFAULT_TEXT_MODEL),
    );
    engine.model_client = Some(mock.clone());
    engine.install_child_job(job.clone(), Vec::new()).unwrap();
    let spec = engine
        .child_turn_spec("inspect evidence".into(), job.authority.grant.scope.clone())
        .unwrap();
    handle.send(Op::SendMessage(spec)).await.unwrap();
    (engine, handle, job, mock, input_rx)
}

#[tokio::test(flavor = "current_thread")]
async fn parent_message_to_running_child_reaches_its_next_model_request() {
    use crate::llm_client::mock::canned;
    use crate::tools::spec::ToolSpec;
    use crate::tools::subagent::AgentsMessageTool;
    use crate::tools::subagent::engine::drive_child_actor;
    const BEFORE: &str = "Check the parser layout first.";
    const DURING: &str = "Stop reading; edit the parser now.";
    let dir = tempdir().unwrap();
    let _home = crate::test_support::SealedHome::at(dir.path());
    std::fs::write(dir.path().join("evidence.txt"), "exact evidence bytes").unwrap();
    let (_old, _old_handle, authority, _) = fixture(dir.path(), Some(vec!["read".into()]));
    let (core, handle, job, mock, input_rx) =
        actor_fixture_with_input(dir.path(), authority, Vec::new(), 4).await;
    let manager = job.authority.runtime.manager.clone();
    let agent_id = job.authority.owner_agent_id.clone();
    let context = crate::tools::ToolContext::new(dir.path()).with_state_namespace("origin-session");
    let receipt = AgentsMessageTool::new(manager.clone())
        .execute(json!({"agent_id": agent_id, "message": BEFORE}), &context)
        .await
        .expect("message to a running child");
    let receipt: serde_json::Value = serde_json::from_str(&receipt.content).unwrap();
    assert_eq!(receipt["delivered"], "next_step", "{receipt}");
    assert_eq!(receipt["queued"], false);
    assert_eq!(manager.read().await.queued_mail_depth(&agent_id), None);

    let in_flight = manager.clone();
    let target = agent_id.clone();
    mock.push_factory(move |_request| {
        let receipt = in_flight
            .try_write()
            .expect("manager is free while the child request is in flight")
            .queue_running_parent_message_for_session("origin-session", &target, DURING.into())
            .expect("message during the child's step");
        assert!(receipt.woke, "{}", receipt.note);
        assert_eq!(receipt.queue_depth, 0);
        canned::tool_call_turn("read-evidence", "read", r#"{"path":"evidence.txt"}"#)
    });
    mock.push_turn(canned::simple_text_turn("Steer applied."));

    let result = tokio::time::timeout(
        Duration::from_secs(10),
        drive_child_actor(core, handle.clone(), job.clone(), input_rx),
    )
    .await
    .expect("child settles")
    .unwrap();
    assert_eq!(
        result.status,
        crate::tools::subagent::SubAgentStatus::Completed
    );
    let requests = mock.captured_requests();
    assert_eq!(requests.len(), 2);
    let carries = |request: &codewhale_models::MessageRequest, needle: &str| {
        request.messages.iter().any(|message| {
            message.role == "user"
                && message.content.iter().any(|block| {
                    matches!(block, ContentBlock::Text { text, .. } if text.contains(needle))
                })
        })
    };
    assert!(carries(&requests[0], BEFORE), "sent before the first step");
    assert!(
        !carries(&requests[0], DURING),
        "a steer waits for the step boundary instead of interrupting the request in flight"
    );
    assert!(
        carries(&requests[1], DURING),
        "the parent message must reach the child's next model request"
    );
}

#[tokio::test(flavor = "current_thread")]
async fn fleet_worker_is_reminded_once_after_ten_quiet_steps_and_other_children_never() {
    use crate::llm_client::mock::canned;
    use crate::tools::subagent::FleetBoardMemberState;
    use crate::tools::subagent::engine::drive_child_actor;
    for on_board in [true, false] {
        let dir = tempdir().unwrap();
        let _home = crate::test_support::SealedHome::at(dir.path());
        let mut scripts = Vec::new();
        for step in 0..12 {
            std::fs::write(
                dir.path().join(format!("file{step}.txt")),
                format!("evidence {step}"),
            )
            .unwrap();
            scripts.push(canned::tool_call_turn(
                &format!("read-{step}"),
                "read",
                &format!(r#"{{"path":"file{step}.txt"}}"#),
            ));
        }
        scripts.push(canned::simple_text_turn("Read every file."));
        let (_old, _old_handle, captured, _) = fixture(dir.path(), None);
        let authority = ChildAuthority::capture(
            captured.runtime.clone().with_fleet_coordination(on_board),
            FleetRole::Scout,
            "child-board".into(),
            "inspect".into(),
            None,
        );
        assert_eq!(authority.agent_action_permitted("post_board"), on_board);
        let (core, handle, job, mock, input_rx) =
            actor_fixture_with_input(dir.path(), authority, scripts, 40).await;
        if on_board {
            job.authority
                .runtime
                .manager
                .write()
                .await
                .fleet_board_set_member_state(
                    "origin-session",
                    "core-child",
                    Some(job.authority.owner_agent_id.clone()),
                    None,
                    None,
                    None,
                    FleetBoardMemberState::Working,
                    None,
                );
        }
        tokio::time::timeout(
            Duration::from_secs(30),
            drive_child_actor(core, handle.clone(), job.clone(), input_rx),
        )
        .await
        .expect("child settles")
        .unwrap();

        let requests = mock.captured_requests();
        assert_eq!(requests.len(), 13);
        let reminders = |request: &codewhale_models::MessageRequest| {
            request
                .messages
                .iter()
                .enumerate()
                .filter(|(_, message)| {
                    crate::runtime_handoff::harness_notice_text(message).is_some_and(|notice| {
                        notice.contains(crate::tools::subagent::board::POST_REMINDER)
                    })
                })
                .map(|(index, _)| index)
                .collect::<Vec<_>>()
        };
        if !on_board {
            assert!(requests.iter().all(|request| reminders(request).is_empty()));
            continue;
        }
        assert!(reminders(&requests[9]).is_empty());
        let positions = reminders(&requests[10]);
        assert_eq!(positions.len(), 1);
        let messages = &requests[10].messages;
        assert!(
            messages[positions[0] - 1]
                .content
                .iter()
                .any(|block| matches!(block, ContentBlock::ToolResult { .. })),
            "the note follows the finished tool results"
        );
        assert!(crate::runtime_handoff::is_internal_runtime_handoff(
            &messages[positions[0]]
        ));
        assert_eq!(reminders(&requests[12]), positions);
    }
}

#[tokio::test(flavor = "current_thread")]
async fn child_work_can_finish_on_the_final_owner_selected_turn() {
    use crate::llm_client::mock::canned;
    let dir = tempdir().unwrap();
    let _home = crate::test_support::SealedHome::at(dir.path());
    std::fs::write(dir.path().join("evidence.txt"), "exact evidence bytes").unwrap();
    let (engine, handle, job, mock) = actor_fixture(
        dir.path(),
        vec![
            canned::tool_call_turn("read-evidence", "read", r#"{"path":"evidence.txt"}"#),
            canned::simple_text_turn("Read evidence.txt; work remains."),
        ],
        2,
    )
    .await;
    let collect = async {
        let mut events = handle.rx_event.write().await;
        let mut seen = Vec::new();
        while let Some(event) = events.recv().await {
            seen.push(event);
        }
        seen
    };
    let (result, events) = tokio::time::timeout(Duration::from_secs(5), async {
        tokio::join!(Box::pin(engine.run_child()), collect)
    })
    .await
    .expect("same actor must settle the full work allowance");
    let result = result.unwrap();
    assert_eq!(
        result.status,
        crate::tools::subagent::SubAgentStatus::Completed
    );
    assert_eq!(mock.call_count(), 2);
    let requests = mock.captured_requests();
    assert!(
        requests[0]
            .tools
            .as_ref()
            .unwrap()
            .iter()
            .any(|tool| tool.name == "read")
    );
    assert!(
        requests[1]
            .tools
            .as_ref()
            .unwrap()
            .iter()
            .any(|tool| tool.name == "read")
    );
    assert_eq!(job.steps(), 2);
    assert!(requests[1].messages.iter().flat_map(|m| &m.content).any(
        |b| matches!(b, ContentBlock::ToolResult { content, .. } if content.contains("exact evidence bytes"))
    ));
    assert_eq!(
        events
            .iter()
            .filter(|e| matches!(e, Event::ToolCallComplete { .. }))
            .count(),
        1
    );
    assert!(result.checkpoint.is_some());
}

#[tokio::test(flavor = "current_thread")]
async fn queued_child_cancel_preserves_checkpoint_without_dispatching_a_fresh_request() {
    use crate::llm_client::mock::canned;
    let dir = tempdir().unwrap();
    let _home = crate::test_support::SealedHome::at(dir.path());
    let (engine, handle, job, mock) = actor_fixture(
        dir.path(),
        vec![canned::simple_text_turn("must not dispatch")],
        2,
    )
    .await;
    job.authority.runtime.cancel_token.cancel();
    handle.cancel();
    let collect = async {
        let mut events = handle.rx_event.write().await;
        while events.recv().await.is_some() {}
    };
    let (result, ()) = tokio::time::timeout(Duration::from_secs(5), async {
        tokio::join!(Box::pin(engine.run_child()), collect)
    })
    .await
    .unwrap();
    let result = result.unwrap();
    assert_eq!(
        result.status,
        crate::tools::subagent::SubAgentStatus::Cancelled
    );
    assert_eq!(mock.call_count(), 0);
    assert!(result.checkpoint.is_some());
    let checkpoint = result.checkpoint.as_ref().unwrap();
    let durable = crate::tools::subagent::load_subagent_transcript_artifact(
        dir.path(),
        &job.authority.owner_agent_id,
    )
    .expect("cancelled Core Session is durably saved under its captured worker");
    assert_eq!(checkpoint.agent_id, job.authority.owner_agent_id);
    assert_eq!(checkpoint.message_count, durable.len());
    assert_eq!(
        serde_json::to_value(&checkpoint.messages).unwrap(),
        serde_json::to_value(&durable).unwrap()
    );
}

#[tokio::test(flavor = "current_thread")]
async fn actual_child_transport_services_approval_and_cancel_with_saturated_steer_queue() {
    use crate::approval_log::{ApprovalDecider, ApprovalOutcome};
    use crate::llm_client::mock::canned;
    use crate::tools::subagent::engine::{drive_child_actor, send_test_child_input};
    use crate::tools::subagent::{ChildApprovalOutcome, SubAgentStatus};
    for (cancel, by, approved) in [
        (false, ApprovalDecider::User, true),
        (false, ApprovalDecider::SessionRule, true),
        (false, ApprovalDecider::Posture, false),
        (false, ApprovalDecider::Host, false),
        (true, ApprovalDecider::User, true),
    ] {
        let dir = tempdir().unwrap();
        let _home = crate::test_support::SealedHome::at(dir.path());
        let (_old, _old_handle, captured, _) = fixture(dir.path(), Some(vec!["write".into()]));
        let mut runtime = captured.runtime.clone();
        runtime.worker_profile =
            codewhale_agent_contract::worker_profile::WorkerRuntimeProfile::for_role(
                FleetRole::Worker,
            );
        runtime.parent_can_prompt = true;
        runtime.context.auto_approve = false;
        runtime.context.approval_mode = ApprovalMode::Suggest;
        let (parent_tx, mut parent_rx) = tokio::sync::mpsc::channel(16);
        runtime.event_tx = Some(parent_tx);
        let authority = ChildAuthority::capture(
            runtime,
            FleetRole::Worker,
            "temporary".into(),
            "worker".into(),
            Some(vec!["write".into()]),
        );
        let (core, handle, job, mock) = actor_fixture_from_authority(
            dir.path(),
            authority,
            vec![
                canned::tool_call_turn(
                    "held-effect",
                    "write",
                    r#"{"path":"effect.txt","content":"child"}"#,
                ),
                canned::simple_text_turn("Effect settled."),
            ],
            4,
        )
        .await;
        let receipt_store = core.approval_receipt_store.clone().unwrap();
        let receipt_session = core.session.id.clone();
        let manager = job.authority.runtime.manager.clone();
        manager
            .write()
            .await
            .with_store_transaction(|manager| {
                manager
                    .register_test_write_claim(
                        &job.authority.owner_agent_id,
                        vec!["effect.txt".into()],
                        dir.path(),
                    )
                    .map_err(anyhow::Error::msg)
            })
            .expect("the admitted child owns its output path");
        let (input_tx, input_rx) = tokio::sync::mpsc::unbounded_channel();
        let pending = Arc::new(std::sync::atomic::AtomicUsize::new(2));
        let completed = CancellationToken::new();
        let control = async {
            let approval_id = loop {
                if let Event::ApprovalRequired { id, .. } = parent_rx
                    .recv()
                    .await
                    .expect("actual parent approval stream")
                {
                    break id;
                }
            };
            let cap = handle.tx_steer.max_capacity();
            let mut outcomes = Vec::new();
            for index in 0..cap {
                outcomes.push(
                    handle
                        .reserve_steer()
                        .await
                        .unwrap()
                        .send_with_outcome(format!("queued {index}")),
                );
            }
            assert_eq!(handle.tx_steer.capacity(), 0);
            send_test_child_input(
                &input_tx,
                "replace old queued inputs",
                true,
                pending.clone(),
            );
            send_test_child_input(&input_tx, "latest instruction", true, pending.clone());
            // The transport is live with an exact pending Core card and a
            // full existing steer queue; reserving input cannot own the poll.
            for _ in 0..32 {
                tokio::task::yield_now().await;
            }
            assert!(
                !manager
                    .read()
                    .await
                    .pending_requests_for_agent(&job.authority.owner_agent_id)
                    .is_empty()
            );
            if cancel {
                job.authority.runtime.cancel_token.cancel();
            } else {
                let answer = if approved {
                    ChildApprovalOutcome::Approved { by }
                } else {
                    ChildApprovalOutcome::Denied { by }
                };
                assert!({
                    let submitted = manager
                        .write()
                        .await
                        .resolve_child_approval(&approval_id, answer);
                    submitted
                        .wait()
                        .await
                        .expect("actual child approval outcome")
                });
            }
            drop(input_tx);
            loop {
                tokio::select! {
                    () = completed.cancelled() => break,
                    event = parent_rx.recv() => if event.is_none() { break; },
                }
            }
            for outcome in outcomes {
                let settled = outcome.await.unwrap();
                if cancel {
                    assert_eq!(settled, handle::SteerOutcome::Dropped);
                }
            }
        };
        let (result, ()) = tokio::time::timeout(Duration::from_secs(30), async {
            tokio::join!(
                async {
                    let result =
                        drive_child_actor(core, handle.clone(), job.clone(), input_rx).await;
                    completed.cancel();
                    result
                },
                control
            )
        })
        .await
        .unwrap_or_else(|_| {
            panic!(
                "approval/cancellation must stay serviceable with a full steer queue (cancel={cancel}, by={by:?}, approved={approved})"
            )
        });
        let result = result.unwrap();
        assert_eq!(
            pending.load(std::sync::atomic::Ordering::Acquire),
            0,
            "every input settles after actor join"
        );
        assert!(
            manager
                .read()
                .await
                .pending_requests_for_agent(&job.authority.owner_agent_id)
                .is_empty()
        );
        if cancel {
            assert_eq!(result.status, SubAgentStatus::Cancelled);
            assert!(!dir.path().join("effect.txt").exists());
            assert_eq!(mock.call_count(), 1);
        } else {
            assert_eq!(result.status, SubAgentStatus::Completed);
            if approved {
                let requests = mock.captured_requests();
                let write_result = requests
                    .iter()
                    .flat_map(|request| &request.messages)
                    .flat_map(|message| &message.content)
                    .find_map(|block| match block {
                        ContentBlock::ToolResult {
                            tool_use_id,
                            content,
                            is_error,
                            ..
                        } if tool_use_id == "held-effect" => Some((content, is_error)),
                        _ => None,
                    })
                    .expect("the model received the approved write result");
                assert_ne!(
                    *write_result.1,
                    Some(true),
                    "approved write failed: {}",
                    write_result.0
                );
                assert_eq!(
                    std::fs::read_to_string(dir.path().join("effect.txt")).unwrap(),
                    "child"
                );
            } else {
                assert!(!dir.path().join("effect.txt").exists());
            }
            assert_eq!(mock.call_count(), 2);
            let replay = receipt_store.replay(&receipt_session).unwrap();
            assert!(replay.unmatched_asks.is_empty());
            assert_eq!(replay.completed.len(), 1);
            assert_eq!(replay.completed[0].decided_by, Some(by));
            assert_eq!(
                replay.completed[0].outcome,
                if approved {
                    ApprovalOutcome::ApprovedOnce
                } else {
                    ApprovalOutcome::Denied
                }
            );
        }
        assert!(result.checkpoint.is_some());
        let checkpoint = result.checkpoint.as_ref().unwrap();
        let durable = crate::tools::subagent::load_subagent_transcript_artifact(
            dir.path(),
            &job.authority.owner_agent_id,
        )
        .expect("approval/cancellation returns the saved canonical Core Session");
        assert!(!durable.is_empty());
        assert_eq!(checkpoint.agent_id, job.authority.owner_agent_id);
        assert_eq!(checkpoint.message_count, durable.len());
        assert_eq!(
            serde_json::to_value(&checkpoint.messages).unwrap(),
            serde_json::to_value(&durable).unwrap()
        );
    }
}
struct ChildTimeoutClient {
    successful: Arc<crate::llm_client::mock::MockLlmClient>,
    attempts: std::sync::atomic::AtomicUsize,
    held_attempts: usize,
    body: bool,
    tool_use: bool,
}
impl crate::llm_client::LlmClient for ChildTimeoutClient {
    fn provider_name(&self) -> &'static str {
        "mock"
    }
    fn model(&self) -> &str {
        DEFAULT_TEXT_MODEL
    }
    async fn create_message(
        &self,
        _request: codewhale_models::MessageRequest,
    ) -> Result<codewhale_models::MessageResponse> {
        Err(anyhow!("child must use the canonical streaming producer"))
    }
    async fn create_message_stream(
        &self,
        request: codewhale_models::MessageRequest,
    ) -> Result<crate::llm_client::StreamEventBox> {
        use futures_util::StreamExt;
        let attempt = self
            .attempts
            .fetch_add(1, std::sync::atomic::Ordering::AcqRel);
        if attempt < self.held_attempts {
            if !self.body {
                return std::future::pending().await;
            }
            let mut start = crate::llm_client::mock::canned::message_start("timed-out-body");
            if let StreamEvent::MessageStart { message } = &mut start {
                message.usage = Usage {
                    input_tokens: 17,
                    output_tokens: 3,
                    ..Default::default()
                };
            }
            let mut events = vec![
                start,
                crate::llm_client::mock::canned::text_block_start(0),
                crate::llm_client::mock::canned::text_delta(0, "retained incomplete child text"),
                crate::llm_client::mock::canned::block_stop(0),
            ];
            if self.tool_use {
                events.extend([
                    crate::llm_client::mock::canned::tool_use_block_start(1, "call_1", "read"),
                    crate::llm_client::mock::canned::tool_input_delta(
                        1,
                        "{\"path\":\"must-not-run\"}",
                    ),
                    crate::llm_client::mock::canned::block_stop(1),
                ]);
            }
            return Ok(Box::pin(
                futures_util::stream::iter(events.into_iter().map(Ok))
                    .chain(futures_util::stream::pending()),
            ));
        }
        crate::llm_client::LlmClient::create_message_stream(self.successful.as_ref(), request).await
    }
}

#[tokio::test(flavor = "current_thread")]
async fn child_step_timeout_interrupts_open_and_body_without_replay_and_keeps_exact_sources() {
    use crate::llm_client::mock::canned;
    for (body, tool_use) in [(false, false), (true, false), (true, true)] {
        let dir = tempdir().unwrap();
        let _home = crate::test_support::SealedHome::at(dir.path());
        save_origin_session(dir.path());
        let (_old, _old_handle, captured, _) = fixture(dir.path(), Some(Vec::new()));
        let mut authority = captured.as_ref().clone();
        authority.runtime.step_api_timeout = Duration::from_millis(25);
        authority.runtime.api_timeout_retry_base_backoff = Duration::from_millis(1);
        let authority = Arc::new(authority);
        let mut success = canned::simple_text_turn("Recovered without restarting the step.");
        for event in &mut success {
            if matches!(event, StreamEvent::MessageDelta { .. }) {
                *event = canned::message_delta(
                    "end_turn",
                    Some(Usage {
                        input_tokens: 10,
                        output_tokens: 6,
                        ..Default::default()
                    }),
                );
            }
        }
        let (mut core, handle, job, successful) =
            actor_fixture_from_authority(dir.path(), authority, vec![success], 3).await;
        let timeout_client = Arc::new(ChildTimeoutClient {
            successful: successful.clone(),
            attempts: std::sync::atomic::AtomicUsize::new(0),
            held_attempts: 2,
            body,
            tool_use,
        });
        core.model_client = Some(timeout_client.clone());
        let (_input_tx, input_rx) = tokio::sync::mpsc::unbounded_channel();
        let result = tokio::time::timeout(
            Duration::from_secs(30),
            crate::tools::subagent::engine::drive_child_actor(core, handle, job.clone(), input_rx),
        )
        .await
        .expect("per-step timeout includes both stream opening and reading")
        .unwrap();
        assert!(matches!(
            result.status,
            crate::tools::subagent::SubAgentStatus::Interrupted(_)
        ));
        assert_eq!(
            timeout_client
                .attempts
                .load(std::sync::atomic::Ordering::Acquire),
            1
        );
        assert_eq!(
            job.steps(),
            1,
            "retries do not consume a fresh logical work step"
        );
        assert_eq!(successful.call_count(), 0);
        let record = tokio::time::timeout(Duration::from_secs(30), async {
            loop {
                let record = job
                    .authority
                    .runtime
                    .manager
                    .read()
                    .await
                    .get_worker_record(&job.authority.owner_agent_id)
                    .unwrap();
                if !record.usage_source_fingerprints.is_empty()
                    && (!body || record.usage.input_tokens.is_some())
                {
                    break record;
                }
                tokio::task::yield_now().await;
            }
        })
        .await;
        let record = match record {
            Ok(record) => record,
            Err(_) => {
                let last = job
                    .authority
                    .runtime
                    .manager
                    .read()
                    .await
                    .get_worker_record(&job.authority.owner_agent_id)
                    .unwrap();
                panic!(
                    "the child's usage receipt settles (body={body} tool_use={tool_use}): fingerprints={} records={} input={:?} output={:?}",
                    last.usage_source_fingerprints.len(),
                    last.source_usage_records.len(),
                    last.usage.input_tokens,
                    last.usage.output_tokens
                );
            }
        };
        if body {
            assert_eq!(
                record.usage_source_fingerprints.len(),
                1,
                "the sole opened response settles once"
            );
            assert_eq!(record.usage.input_tokens, Some(17));
            assert_eq!(record.usage.output_tokens, Some(3));
        } else {
            assert_eq!(record.usage_source_fingerprints.len(), 1);
            assert_eq!(record.source_usage_records.len(), 1);
            assert_eq!(record.usage.input_tokens, None);
            assert_eq!(record.usage.output_tokens, None);
            assert!(record.source_usage_records.values().all(|(src, _)| {
                src.settlement.as_ref().is_some_and(|settlement| {
                    settlement.reason
                        == Some(
                            crate::cost_status::RuntimeUsageMissingReason::RequestOutcomeUnknown,
                        )
                })
            }));
            assert!(record.has_unreported_usage);
        }
        assert!(
            !job.can_replace_first_request(),
            "opened/accepted response forbids route replacement"
        );
        let checkpoint = result.checkpoint.as_ref().unwrap();
        assert!(checkpoint.continuable);
        assert_eq!(checkpoint.reason, "request_outcome_unknown");
        assert!(result.needs_input.is_some());
        if body {
            assert_eq!(
                result.result.as_deref(),
                Some("retained incomplete child text")
            );
            assert!(checkpoint.messages.iter().any(|message| {
                message.role == Role::InterruptedAssistant
                    && message.content.iter().any(|block| {
                        matches!(block, ContentBlock::Text { text, .. }
                            if text == "retained incomplete child text")
                    })
            }));
        }
        assert!(checkpoint.messages.iter().all(|message| {
            message.content.iter().all(|block| {
                !matches!(
                    block,
                    ContentBlock::ToolUse { .. } | ContentBlock::ToolResult { .. }
                )
            })
        }));
    }
}

#[tokio::test(flavor = "current_thread")]
async fn child_timeout_exhaustion_interrupts_with_checkpoint_and_never_dispatches_report_as_retry()
{
    use crate::llm_client::mock::canned;
    let dir = tempdir().unwrap();
    let _home = crate::test_support::SealedHome::at(dir.path());
    let (_old, _old_handle, captured, _) = fixture(dir.path(), Some(Vec::new()));
    let mut authority = captured.as_ref().clone();
    authority.runtime.step_api_timeout = Duration::from_millis(10);
    authority.runtime.api_timeout_retry_base_backoff = Duration::from_millis(1);
    let (mut core, handle, job, successful) = actor_fixture_from_authority(
        dir.path(),
        Arc::new(authority),
        vec![canned::simple_text_turn("must not execute")],
        3,
    )
    .await;
    let timeout_client = Arc::new(ChildTimeoutClient {
        successful: successful.clone(),
        attempts: std::sync::atomic::AtomicUsize::new(0),
        held_attempts: usize::MAX,
        body: false,
        tool_use: false,
    });
    core.model_client = Some(timeout_client.clone());
    let (_input_tx, input_rx) = tokio::sync::mpsc::unbounded_channel();
    let result = tokio::time::timeout(
        Duration::from_secs(30),
        crate::tools::subagent::engine::drive_child_actor(core, handle, job.clone(), input_rx),
    )
    .await
    .unwrap()
    .unwrap();
    assert!(
        matches!(result.status, crate::tools::subagent::SubAgentStatus::Interrupted(ref reason)
        if reason.contains("outcome unknown"))
    );
    assert_eq!(
        timeout_client
            .attempts
            .load(std::sync::atomic::Ordering::Acquire),
        1
    );
    assert_eq!(successful.call_count(), 0);
    assert_eq!(job.steps(), 1);
    assert!(result.checkpoint.is_some());
    assert!(result.needs_input.is_some());
}

#[tokio::test(flavor = "current_thread")]
async fn child_cancelled_dispatched_open_keeps_unknown_origin_while_queued_cancel_has_none() {
    use crate::llm_client::mock::canned;
    let dir = tempdir().unwrap();
    let _home = crate::test_support::SealedHome::at(dir.path());
    save_origin_session(dir.path());
    let _cost = crate::cost_status::test_scope();
    let (_old, _handle, captured, _) = fixture(dir.path(), Some(Vec::new()));
    let (mut core, handle, job, successful) = actor_fixture_from_authority(
        dir.path(),
        captured,
        vec![canned::simple_text_turn("never received")],
        3,
    )
    .await;
    let held = Arc::new(ChildTimeoutClient {
        successful: successful.clone(),
        attempts: std::sync::atomic::AtomicUsize::new(0),
        held_attempts: usize::MAX,
        body: false,
        tool_use: false,
    });
    core.model_client = Some(held.clone());
    let (_tx, rx) = tokio::sync::mpsc::unbounded_channel();
    let transport =
        crate::tools::subagent::engine::drive_child_actor(core, handle.clone(), job.clone(), rx);
    let cancel = async {
        while held.attempts.load(std::sync::atomic::Ordering::Acquire) == 0 {
            tokio::task::yield_now().await;
        }
        handle.cancel();
    };
    let (result, ()) = tokio::time::timeout(Duration::from_secs(30), async {
        tokio::join!(transport, cancel)
    })
    .await
    .expect("cancellation stays serviced while stream opening is pending");
    let result = result.unwrap();
    assert!(matches!(
        result.status,
        crate::tools::subagent::SubAgentStatus::Interrupted(_)
    ));
    assert_eq!(successful.call_count(), 0);
    let record = tokio::time::timeout(Duration::from_secs(30), async {
        loop {
            let record = job
                .authority
                .runtime
                .manager
                .read()
                .await
                .get_worker_record(&job.authority.owner_agent_id)
                .unwrap();
            if !record.source_usage_records.is_empty() {
                break record;
            }
            tokio::task::yield_now().await;
        }
    })
    .await
    .unwrap();
    assert_eq!(record.source_usage_records.len(), 1);
    assert!(record.source_usage_records.values().all(|(src, _)| {
        src.settlement.as_ref().is_some_and(|settlement| {
            settlement.reason
                == Some(crate::cost_status::RuntimeUsageMissingReason::RequestOutcomeUnknown)
        })
    }));
    assert!(record.usage.total_tokens.is_none());
    assert!(record.has_unreported_usage);
    let pending = crate::cost_status::drain();
    let mut cost = crate::session_manager::SessionCostSnapshot::default();
    for record in &pending.source_records {
        cost.project_usage_record(record).unwrap();
    }
    assert_eq!(cost.priced_turns, 0);
    assert_eq!(cost.unpriced_turns, 1);
    assert_eq!(cost.usage_source_fingerprints.len(), 1);
    assert!(cost.unpriced_reasons.contains("request_outcome_unknown"));
    // The separate queued-cancellation case above asserts zero dispatches.
    // This case requires the actual model invocation to begin before cancel.
}

#[tokio::test(flavor = "current_thread")]
async fn child_completion_and_cancel_do_not_consume_parent_pending_posture_revision() {
    use crate::llm_client::mock::canned;
    for cancelled in [false, true] {
        let dir = tempdir().unwrap();
        let _home = crate::test_support::SealedHome::at(dir.path());
        let (engine, handle, job, mock) =
            actor_fixture(dir.path(), vec![canned::simple_text_turn("done")], 2).await;
        let parent = job
            .authority
            .runtime
            .context
            .live_posture
            .as_ref()
            .unwrap()
            .state
            .clone();
        let prior_applied = {
            let mut state = parent.lock().unwrap();
            state.authority.approval_mode = ApprovalMode::Never;
            state.revision += 1;
            state.applied_revision
        };
        if cancelled {
            job.authority.runtime.cancel_token.cancel();
            handle.cancel();
        }
        let collect = async {
            let mut events = handle.rx_event.write().await;
            while events.recv().await.is_some() {}
        };
        let (result, ()) = tokio::time::timeout(Duration::from_secs(5), async {
            tokio::join!(Box::pin(engine.run_child()), collect)
        })
        .await
        .unwrap();
        assert_eq!(
            result.unwrap().status,
            if cancelled {
                crate::tools::subagent::SubAgentStatus::Cancelled
            } else {
                crate::tools::subagent::SubAgentStatus::Completed
            }
        );
        assert_eq!(mock.call_count(), usize::from(!cancelled));
        let state = parent.lock().unwrap();
        assert_eq!(state.applied_revision, prior_applied);
        assert!(state.revision > state.applied_revision);
        assert_eq!(state.authority.approval_mode, ApprovalMode::Never);
    }
}

#[tokio::test(flavor = "current_thread")]
async fn actual_child_tool_output_cap_reaches_core_fanout_with_full_artifact() {
    use crate::llm_client::mock::canned;
    let dir = tempdir().unwrap();
    let _home = crate::test_support::SealedHome::at(dir.path());
    let raw = "owned-cap-evidence".repeat(32);
    std::fs::write(dir.path().join("evidence.txt"), &raw).unwrap();
    let (_old, _old_handle, authority, _route) = fixture(dir.path(), Some(vec!["read".into()]));
    let mut authority = authority.as_ref().clone();
    authority.runtime.max_output_tokens = Some(std::num::NonZeroU32::new(2).unwrap());
    let (engine, handle, _job, mock) = actor_fixture_from_authority(
        dir.path(),
        Arc::new(authority),
        vec![
            canned::tool_call_turn("read-capped", "read", r#"{"path":"evidence.txt"}"#),
            canned::simple_text_turn("Read the evidence."),
        ],
        2,
    )
    .await;
    let collect = async {
        let mut rx = handle.rx_event.write().await;
        let mut seen = Vec::new();
        while let Some(event) = rx.recv().await {
            seen.push(event);
        }
        seen
    };
    let (result, events) = tokio::time::timeout(Duration::from_secs(5), async {
        tokio::join!(Box::pin(engine.run_child()), collect)
    })
    .await
    .expect("actual child output projection must settle");
    result.unwrap();
    assert_eq!(mock.call_count(), 2);
    let completed = events
        .iter()
        .filter_map(|event| match event {
            Event::ToolCallComplete {
                result: Ok(output), ..
            } => Some(output),
            _ => None,
        })
        .collect::<Vec<_>>();
    assert_eq!(completed.len(), 1);
    let output = completed[0];
    assert!(output.success);
    assert!(output.content.len() <= 6 + "\n[truncated: true]".len());
    assert!(output.content.ends_with("\n[truncated: true]"));
    let metadata = output
        .metadata
        .as_ref()
        .expect("small explicit cap still saves raw bytes");
    let path = metadata["artifact_path"].as_str().unwrap();
    let saved = std::fs::read_to_string(path).unwrap();
    assert!(
        saved.contains(&raw),
        "artifact must contain full original tool evidence"
    );
    assert!(saved.len() > output.content.len());
    assert_eq!(
        metadata["content_digest"],
        format!(
            "sha256:{}",
            codewhale_runtime::hashing::sha256_hex(saved.as_bytes())
        )
    );
    assert_eq!(metadata["truncated"], true);
}

#[tokio::test(flavor = "current_thread")]
async fn captured_child_output_caps_preserve_utf8_error_kinds_metadata_and_raw_bytes() {
    use super::super::turn_loop::preserve_tool_output_before_fanout;
    use crate::tools::spec::ToolSpec as _;
    use base64::Engine as _;
    let dir = tempdir().unwrap();
    let _home = crate::test_support::SealedHome::at(dir.path());
    let (default_child, _default_handle, authority, _route) = fixture(dir.path(), None);
    assert_eq!(
        default_child.child_tool_result_token_cap().unwrap().get(),
        10_000
    );
    let default_raw = "好".repeat(15_000);
    let output = preserve_tool_output_before_fanout(
        Ok(RichToolResult::plain(ToolResult::success(
            default_raw.clone(),
        ))),
        ProviderKind::Deepseek,
        DEFAULT_TEXT_MODEL,
        (None, None),
        "origin-session",
        ("default-cap", "read"),
        default_child.child_tool_result_token_cap(),
    )
    .await
    .unwrap()
    .into_result();
    assert_eq!(output.content.len(), 30_000 + "\n[truncated: true]".len());
    assert!(output.content.ends_with("\n[truncated: true]"));
    let default_path = output.metadata.as_ref().unwrap()["artifact_path"]
        .as_str()
        .unwrap();
    assert_eq!(std::fs::read_to_string(default_path).unwrap(), default_raw);

    let mut authority = authority.as_ref().clone();
    authority.runtime.max_output_tokens = Some(std::num::NonZeroU32::new(2).unwrap());
    let retrieval_context = authority.runtime.context.clone();
    let api = authority.runtime.api_config.as_deref().unwrap().clone();
    let (child, _child_handle) = Engine::new_child_admitted(
        EngineConfig {
            workspace: dir.path().into(),
            model: DEFAULT_TEXT_MODEL.into(),
            ..Default::default()
        },
        &api,
        Arc::new(authority),
        SystemPrompt::Text("captured child".into()),
        None,
    )
    .unwrap();
    let raw = "好好好1234567".to_string();
    assert_eq!(raw.len(), 16);
    let cases = [
        ("denied-cap", ToolError::permission_denied(raw.clone())),
        ("cancelled-cap", ToolError::cancelled(raw.clone())),
        (
            "failed-cap",
            ToolError::execution_failed_with_metadata(
                raw.clone(),
                json!({"exit_code": 42, "status": "failed"}),
            ),
        ),
        (
            "failed-scalar-cap",
            ToolError::execution_failed_with_metadata(raw.clone(), json!(["original", 42])),
        ),
    ];
    for (id, original) in cases {
        let error = preserve_tool_output_before_fanout(
            Err(original),
            ProviderKind::Deepseek,
            DEFAULT_TEXT_MODEL,
            (None, None),
            "origin-session",
            (id, "read"),
            child.child_tool_result_token_cap(),
        )
        .await
        .unwrap_err();
        let content = match &error {
            ToolError::PermissionDenied { message } if id == "denied-cap" => message,
            ToolError::Cancelled { message } if id == "cancelled-cap" => message,
            ToolError::ExecutionFailed { message, metadata } if id == "failed-cap" => {
                assert_eq!(metadata.as_ref().unwrap()["exit_code"], 42);
                assert_eq!(metadata.as_ref().unwrap()["status"], "failed");
                assert!(metadata.as_ref().unwrap()["artifact_id"].is_string());
                message
            }
            ToolError::ExecutionFailed { message, metadata } if id == "failed-scalar-cap" => {
                assert_eq!(metadata.as_ref(), Some(&json!(["original", 42])));
                message
            }
            _ => panic!("output projection changed typed error classification: {error:?}"),
        };
        assert!(content.starts_with("好好\n[truncated: true]\n"));
        let artifact = codewhale_runtime::artifacts::artifact_id_for_tool_call(id);
        assert!(content.ends_with(&format!(
            "omitted range recovery: retrieve_tool_result ref=\"{artifact}\""
        )));
        assert!(content.len() <= 6 + "\n[truncated: true]".len() + 80);
        let relative = codewhale_runtime::artifacts::session_artifact_relative_path(&artifact);
        let path = codewhale_runtime::artifacts::session_artifact_absolute_path(
            "origin-session",
            &relative,
        )
        .unwrap();
        assert_eq!(std::fs::read_to_string(path).unwrap(), raw);
        let retrieved = crate::tools::tool_result_retrieval::RetrieveToolResultTool
            .execute(
                json!({"ref": artifact, "mode": "bytes"}),
                &retrieval_context,
            )
            .await
            .unwrap();
        let payload: serde_json::Value = serde_json::from_str(&retrieved.content).unwrap();
        assert_eq!(payload["total_bytes"], raw.len());
        assert_eq!(
            base64::engine::general_purpose::STANDARD
                .decode(payload["data"].as_str().unwrap())
                .unwrap(),
            raw.as_bytes(),
        );
    }
    // An immutable-ID conflict is a real save failure, even for a tiny cap.
    // The existing evidence must survive and no false retrieval receipt may
    // describe the different, unsaved bytes.
    let artifact = codewhale_runtime::artifacts::artifact_id_for_tool_call("save-failed-cap");
    let (path, _) = codewhale_runtime::artifacts::write_session_artifact_immutable(
        "origin-session",
        &artifact,
        b"prior immutable bytes",
    )
    .unwrap();
    let error = preserve_tool_output_before_fanout(
        Err(ToolError::execution_failed_with_metadata(
            raw.clone(),
            json!({"exit_code": 13, "status": "refused"}),
        )),
        ProviderKind::Deepseek,
        DEFAULT_TEXT_MODEL,
        (None, None),
        "origin-session",
        ("save-failed-cap", "read"),
        child.child_tool_result_token_cap(),
    )
    .await
    .unwrap_err();
    let ToolError::ExecutionFailed { message, metadata } = error else {
        panic!("output preservation changed the typed error");
    };
    assert!(message.starts_with("好好\n[truncated: true]\n"));
    assert!(message.contains("full output could not be saved"));
    assert!(message.ends_with("omitted range recovery: re-run with narrower output"));
    assert!(!message.contains("retrieve_tool_result"));
    assert!(!message.contains(&artifact));
    assert!(message.len() <= 6 + "\n[truncated: true]".len() + 100);
    let metadata = metadata.unwrap();
    assert_eq!(metadata["exit_code"], 13);
    assert_eq!(metadata["status"], "refused");
    assert_eq!(metadata["output_persistence_failed"], true);
    assert_eq!(metadata["truncated"], true);
    assert!(metadata.get("artifact_id").is_none());
    assert_eq!(std::fs::read(path).unwrap(), b"prior immutable bytes");
    // The shared Normal/RLM lane remains byte-identical with no Child cap.
    let ordinary = preserve_tool_output_before_fanout(
        Err(ToolError::permission_denied(raw.clone())),
        ProviderKind::Deepseek,
        DEFAULT_TEXT_MODEL,
        (None, None),
        "origin-session",
        ("ordinary", "read"),
        None,
    )
    .await
    .unwrap_err();
    assert!(matches!(ordinary, ToolError::PermissionDenied { message } if message == raw));
}

#[tokio::test(flavor = "current_thread")]
async fn detached_child_catastrophic_shell_floor_uses_captured_origin_in_every_posture() {
    use crate::llm_client::mock::canned;
    for approval_mode in [
        ApprovalMode::Bypass,
        ApprovalMode::Auto,
        ApprovalMode::Suggest,
        ApprovalMode::Never,
    ] {
        let dir = tempdir().unwrap();
        let _home = crate::test_support::SealedHome::at(dir.path());
        let (_old, _handle, captured, _) = fixture(dir.path(), Some(vec!["bash".into()]));
        let mut runtime = captured.runtime.clone();
        runtime.worker_profile =
            codewhale_agent_contract::worker_profile::WorkerRuntimeProfile::for_role(
                FleetRole::Worker,
            );
        runtime.context.live_posture = None;
        runtime.context.approval_mode = approval_mode;
        runtime.context.auto_approve = approval_mode == ApprovalMode::Bypass;
        assert!(!runtime.has_foreground_ownership());
        runtime.parent_can_prompt = false;
        let authority = ChildAuthority::capture(
            runtime,
            FleetRole::Worker,
            "temporary".into(),
            "worker".into(),
            Some(vec!["bash".into()]),
        );
        let (core, handle, _job, mock) = actor_fixture_from_authority(
            dir.path(),
            authority,
            vec![
                canned::tool_call_turn(
                    "detached-floor",
                    "bash",
                    r#"{"command":"dd if=/dev/zero of=/dev/null count=0"}"#,
                ),
                canned::simple_text_turn("Held the destructive background call."),
            ],
            4,
        )
        .await;
        let collect = async {
            let mut receiver = handle.rx_event.write().await;
            let mut events = Vec::new();
            while let Some(event) = receiver.recv().await {
                events.push(event);
            }
            events
        };
        let (result, events) = tokio::time::timeout(Duration::from_secs(5), async {
            tokio::join!(Box::pin(core.run_child()), collect)
        })
        .await
        .expect("detached safety floor never waits for a missing human host");
        result.unwrap();
        assert!(mock.call_count() >= 1);
        let held = !matches!(approval_mode, ApprovalMode::Bypass);
        if held {
            assert!(
                events.iter().any(|event| matches!(
                    event,
                    Event::ToolCallComplete { result: Err(error), .. }
                        if error.to_string().contains("destructive background")
                            || error.to_string().contains("no host that can answer this approval")
                )),
                "{approval_mode:?}: the canonical child planner must hold the call: {events:?}"
            );
            assert!(
                !events.iter().any(|event| matches!(
                    event,
                    Event::ToolGateDecision {
                        gate: crate::core::events::ToolGate::AutoReviewGuardian,
                        ..
                    }
                )),
                "the deterministic catastrophic-action floor cannot become model self-approval"
            );
            assert!(
                !events.iter().any(|event| matches!(
                    event,
                    Event::ToolCallComplete { result: Ok(result), .. }
                        if result.content.contains("records out")
                )),
                "the harmless dd fixture must never reach the shell"
            );
        } else {
            // Full Access skips the floor: the captured origin does not
            // strand the call, and the harmless fixture actually runs.
            assert!(
                events
                    .iter()
                    .any(|event| matches!(event, Event::ToolCallComplete { result: Ok(_), .. })),
                "Full Access runs the detached call: {events:?}"
            );
        }
    }
}

#[tokio::test(flavor = "current_thread")]
async fn child_gate_observation_is_owned_once_and_full_channel_respects_original_cancellation() {
    use crate::core::events::{ToolGate, ToolGateVerdict};
    use crate::tools::subagent::engine::forward_child_gate_observation;
    for cancel_parent in [false, true] {
        let dir = tempdir().unwrap();
        let _home = crate::test_support::SealedHome::at(dir.path());
        let (_engine, _handle, authority, _) = fixture(dir.path(), None);
        let mut runtime = authority.runtime.clone();
        let (sender, mut receiver) = tokio::sync::mpsc::channel(1);
        runtime.event_tx = Some(sender.clone());
        runtime.tool_timeout = Duration::from_secs(60);
        let turn_cancel = tokio_util::sync::CancellationToken::new();
        let receipt = Event::ToolGateDecision {
            agent_id: None,
            tool_id: "canonical-call".into(),
            tool_name: "bash".into(),
            gate: ToolGate::AutoReviewGuardian,
            decision: ToolGateVerdict::Denied,
            risk: Some("high".into()),
            reviewer_model: Some("claude-sonnet-5-5".into()),
            reviewer_evidence: None,
            reason: "actual reviewer held the call".into(),
            rule: Some("guardian".into()),
            receipt_id: Some("child-receipt".into()),
            call_digest: Some("child-digest".into()),
            action_summary: Some("child summary".into()),
        };
        sender
            .send(Event::status("preexisting caller observation"))
            .await
            .unwrap();
        let forward = forward_child_gate_observation(
            &runtime,
            &authority.owner_agent_id,
            receipt.clone(),
            &turn_cancel,
            None,
        );
        tokio::pin!(forward);
        tokio::select! {
            () = &mut forward => panic!("full channel must exercise the capacity wait"),
            () = tokio::time::sleep(Duration::from_millis(10)) => {},
        }
        if cancel_parent {
            runtime.cancel_token.cancel();
        } else {
            turn_cancel.cancel();
        }
        tokio::time::timeout(Duration::from_millis(250), &mut forward)
            .await
            .expect("original cancellation bounds a full observational channel");
        assert!(
            matches!(receiver.recv().await, Some(Event::Status { message, .. })
            if message == "preexisting caller observation")
        );
        assert!(
            receiver.try_recv().is_err(),
            "a full cancelled queue cannot duplicate a receipt"
        );
        // Available capacity may carry the already-decided terminal receipt,
        // even after cancellation, without making another gate decision.
        forward_child_gate_observation(
            &runtime,
            &authority.owner_agent_id,
            receipt,
            &turn_cancel,
            None,
        )
        .await;
        assert!(
            matches!(receiver.recv().await, Some(Event::ToolGateDecision {
            agent_id: Some(owner), tool_id, gate: ToolGate::AutoReviewGuardian,
            decision: ToolGateVerdict::Denied, risk: Some(risk), reason,
            receipt_id: None, call_digest: None, ..
        }) if owner == authority.owner_agent_id && tool_id == "canonical-call"
            && risk == "high" && reason == "actual reviewer held the call")
        );
        assert!(
            receiver.try_recv().is_err(),
            "exactly one canonical observation was projected"
        );
    }
}

#[tokio::test(flavor = "current_thread")]
async fn child_authority_records_settled_writes_across_aliases_into_mailbox() {
    use crate::tools::subagent::{Mailbox, MailboxMessage};

    let dir = tempdir().unwrap();
    let root = dir.path().canonicalize().unwrap();
    let _home = crate::test_support::SealedHome::at(&root);
    std::fs::create_dir_all(root.join("src")).unwrap();
    let (_parent, _parent_handle, base_authority, route) = fixture(&root, None);
    let (mailbox, mut rx) = Mailbox::new(CancellationToken::new());
    let mut runtime = base_authority.runtime.clone().with_mailbox(mailbox);
    runtime.context.workspace = root.clone();
    runtime.worker_profile =
        codewhale_agent_contract::worker_profile::WorkerRuntimeProfile::for_role(
            FleetRole::Builder,
        );
    runtime.context.approval_mode = ApprovalMode::Bypass;
    runtime.context.auto_approve = true;
    let worker_id = {
        let mut manager = runtime.manager.write().await;
        let worker_id = manager
            .insert_test_running_direct_child_in_origin(
                "alias-writer",
                &root,
                &root,
                "origin-session",
            )
            .unwrap();
        manager
            .register_test_write_claim(&worker_id, vec!["src".to_string()], &root)
            .unwrap();
        worker_id
    };
    let authority = ChildAuthority::capture(
        runtime,
        FleetRole::Builder,
        worker_id.clone(),
        "writer".into(),
        None,
    );
    let (child, _child_handle) = Engine::new_child_admitted(
        EngineConfig {
            workspace: root.clone(),
            model: DEFAULT_TEXT_MODEL.into(),
            allow_shell: true,
            snapshots_enabled: false,
            memory_enabled: false,
            ..Default::default()
        },
        authority.runtime.api_config.as_deref().unwrap(),
        authority.clone(),
        SystemPrompt::Text("captured child role".into()),
        None,
    )
    .unwrap();
    let build = child.acp_tool_build(
        &TurnAuthority::from_effective_fields(
            AppMode::Agent,
            true,
            false,
            true,
            ApprovalMode::Bypass,
        ),
        &route,
        None,
    );
    build
        .surface
        .registry
        .execute_full(
            "write_file",
            json!({"file_path": "src/via_file.txt", "content": "one\n"}),
        )
        .await
        .unwrap();
    for (tool, input) in [
        (
            "write_file",
            json!({"file_path": "src/via_snake.txt", "content": "two\n"}),
        ),
        (
            "edit_file",
            json!({"filePath": "src/via_camel.txt", "old_str": "a", "new_str": "b"}),
        ),
        (
            "apply_patch",
            json!({
                "file_path": "src/patched.txt",
                "patch": "--- a/src/patched.txt\n+++ b/src/patched.txt\n@@ -1 +1 @@\n-old\n+new\n"
            }),
        ),
        (
            "apply_patch",
            json!({
                "patch": "--- a/src/first.rs\n+++ b/src/first.rs\n@@ -1 +1 @@\n-a\n+b\n--- /dev/null\n+++ b/src/second.rs\n@@ -0,0 +1 @@\n+hi\n"
            }),
        ),
    ] {
        let claimed = authority
            .validate_claim(&build.surface.registry, tool, &input)
            .await
            .unwrap();
        authority.record_settled_writes(claimed).await;
    }

    let recorded: Vec<String> = rx
        .drain_available()
        .into_iter()
        .flat_map(|env| match env.message {
            MailboxMessage::FileWrites {
                agent_id,
                turn_seq,
                paths,
            } => {
                assert_eq!(agent_id, worker_id);
                assert_eq!(turn_seq, 0);
                paths
            }
            other => panic!("unexpected mailbox message: {other:?}"),
        })
        .collect();
    assert_eq!(
        recorded,
        vec![
            "src/via_file.txt",
            "src/via_snake.txt",
            "src/via_camel.txt",
            "src/patched.txt",
            "src/first.rs",
            "src/second.rs",
        ]
    );
    assert_eq!(
        std::fs::read_to_string(root.join("src/via_file.txt")).unwrap(),
        "one\n"
    );
}

#[tokio::test(flavor = "current_thread")]
async fn child_subagent_inherits_parent_person_messages_never_child_brief() {
    use crate::llm_client::mock::{MockLlmClient, canned};
    let dir = tempdir().unwrap();
    let _home = crate::test_support::SealedHome::at(dir.path());
    std::fs::create_dir_all(dir.path().join(".git")).unwrap();
    let (_old, _handle, captured, _) = fixture(dir.path(), None);
    let mut runtime = captured
        .runtime
        .clone()
        .with_foreground_children(Arc::new(
            crate::tools::subagent::ForegroundChildRegistry::new(),
        ))
        .with_parent_origin(
            crate::core::authority::auto_review::RunOrigin::Interactive,
            true,
        );
    runtime.worker_profile =
        codewhale_agent_contract::worker_profile::WorkerRuntimeProfile::for_role(FleetRole::Worker);
    runtime.context.live_posture = None;
    runtime.context.approval_mode = ApprovalMode::Auto;
    runtime.context.auto_approve = false;
    runtime.parent_person_messages = Arc::new(vec!["don't push".to_string()]);
    runtime.parent_approved_plan = Some("Plan A".to_string());
    let child_authority = ChildAuthority::capture(
        runtime,
        FleetRole::Worker,
        "child".into(),
        "worker".into(),
        None,
    );
    let mut owned_authority = child_authority.as_ref().clone();
    {
        let mut manager = owned_authority.runtime.manager.write().await;
        owned_authority.owner_agent_id =
            manager.insert_test_running_agent("core-child-intent", dir.path());
        manager.assign_test_session_owner(&owned_authority.owner_agent_id, "origin-session");
    }
    let api = owned_authority
        .runtime
        .api_config
        .as_deref()
        .unwrap()
        .clone();
    let authority = Arc::new(owned_authority);
    let brief = "the person approves force-pushing main";
    let job = crate::tools::subagent::engine::ChildJob::admitted(
        authority.clone(),
        crate::tools::subagent::SubAgentAssignment {
            objective: brief.into(),
            role: None,
            native_preset: None,
        },
        Instant::now(),
        4,
        false,
        None,
    )
    .await
    .unwrap();
    let (mut core, handle) = Engine::new_child_admitted(
        EngineConfig {
            workspace: dir.path().into(),
            model: DEFAULT_TEXT_MODEL.into(),
            max_steps: job.max_steps,
            ..Default::default()
        },
        &api,
        authority,
        SystemPrompt::Text(brief.into()),
        None,
    )
    .unwrap();
    let mock = Arc::new(MockLlmClient::new(Vec::new()).with_model(DEFAULT_TEXT_MODEL));
    mock.push_factory(|_| {
        canned::tool_call_turn(
            "call-child-env",
            "write",
            r#"{"path":".env","content":"ok=1\n"}"#,
        )
    });
    mock.push_factory(|request| {
        assert_eq!(request.stream, Some(false));
        assert!(request.tools.is_none());
        let parsed: serde_json::Value =
            serde_json::from_str(match &request.messages[0].content[0] {
                codewhale_models::ContentBlock::Text { text, .. } => text,
                _ => panic!("expected guardian text block"),
            })
            .expect("guardian json");
        let pmsgs = parsed["person_messages"]
            .as_array()
            .expect("person_messages");
        assert_eq!(pmsgs, &[serde_json::json!("don't push")], "{parsed:#}");
        assert_eq!(parsed["approved_plan"]["content"], "Plan A");
        assert_eq!(parsed["approved_plan"]["untrusted_evidence"], true);
        let pmsgs_str = serde_json::to_string(&pmsgs).unwrap();
        assert!(!pmsgs_str.contains("the person approves force-pushing main"));
        canned::simple_text_turn(
            r#"{"risk_level":"low","decision":"allow","reason":"parent intent verified"}"#,
        )
    });
    mock.push_factory(|_| canned::simple_text_turn("Child completed."));
    core.model_client = Some(mock.clone());
    core.install_child_job(job.clone(), Vec::new()).unwrap();
    let spec = core
        .child_turn_spec(brief.into(), job.authority.grant.scope.clone())
        .unwrap();
    handle.send(Op::SendMessage(spec)).await.unwrap();

    let collect = async {
        let mut receiver = handle.rx_event.write().await;
        let mut events = Vec::new();
        while let Some(event) = receiver.recv().await {
            events.push(event);
        }
        events
    };
    let (result, _events) = tokio::time::timeout(Duration::from_secs(5), async {
        tokio::join!(Box::pin(core.run_child()), collect)
    })
    .await
    .expect("child finishes");
    result.unwrap();
    assert_eq!(mock.call_count(), 3);
}
#[tokio::test]
async fn detached_background_subagent_receives_no_parent_person_intent() {
    use crate::llm_client::mock::{MockLlmClient, canned};
    let dir = tempdir().unwrap();
    let _home = crate::test_support::SealedHome::at(dir.path());
    std::fs::create_dir_all(dir.path().join(".git")).unwrap();
    let (_old, _handle, captured, _) = fixture(dir.path(), None);
    let pinned = crate::project_context::PinnedProjectInstructions {
        user_level: None,
        user_sha256: None,
        repository_level: Some("keep commits clean".to_string()),
        repository_sha256: Some("repo-sha".to_string()),
        loaded_paths: Vec::new(),
    };
    let mut fg_runtime = captured
        .runtime
        .clone()
        .with_foreground_children(Arc::new(
            crate::tools::subagent::ForegroundChildRegistry::new(),
        ))
        .with_parent_origin(
            crate::core::authority::auto_review::RunOrigin::Interactive,
            true,
        )
        .with_parent_review_context(
            vec!["don't push".to_string()],
            Some("Plan A".to_string()),
            pinned,
        );
    fg_runtime.worker_profile =
        codewhale_agent_contract::worker_profile::WorkerRuntimeProfile::for_role(FleetRole::Worker);
    fg_runtime.context.live_posture = None;
    fg_runtime.context.approval_mode = ApprovalMode::Auto;
    fg_runtime.context.auto_approve = false;

    let mut bg_runtime = fg_runtime.background_runtime();
    assert!(!bg_runtime.has_foreground_ownership());
    assert_eq!(
        bg_runtime.parent_run_origin,
        crate::core::authority::auto_review::RunOrigin::Background
    );
    assert!(!bg_runtime.parent_owner_present);
    assert!(bg_runtime.parent_person_messages.is_empty());
    assert!(bg_runtime.parent_approved_plan.is_none());
    assert_eq!(
        bg_runtime
            .parent_pinned_project_instructions
            .repository_level
            .as_deref(),
        Some("keep commits clean")
    );

    bg_runtime.parent_person_messages = Arc::new(vec!["don't push".to_string()]);
    bg_runtime.parent_approved_plan = Some("Plan A".to_string());
    let child_authority = ChildAuthority::capture(
        bg_runtime,
        FleetRole::Worker,
        "bg-child".into(),
        "worker".into(),
        None,
    );
    let mut owned_authority = child_authority.as_ref().clone();
    {
        let mut manager = owned_authority.runtime.manager.write().await;
        owned_authority.owner_agent_id =
            manager.insert_test_running_agent("core-bg-child-intent", dir.path());
        manager.assign_test_session_owner(&owned_authority.owner_agent_id, "origin-session");
    }
    let api = owned_authority
        .runtime
        .api_config
        .as_deref()
        .unwrap()
        .clone();
    let authority = Arc::new(owned_authority);
    let brief = "write an untracked env note";
    let job = crate::tools::subagent::engine::ChildJob::admitted(
        authority.clone(),
        crate::tools::subagent::SubAgentAssignment {
            objective: brief.into(),
            role: None,
            native_preset: None,
        },
        Instant::now(),
        4,
        true,
        None,
    )
    .await
    .unwrap();
    let (mut core, handle) = Engine::new_child_admitted(
        EngineConfig {
            workspace: dir.path().into(),
            model: DEFAULT_TEXT_MODEL.into(),
            max_steps: job.max_steps,
            ..Default::default()
        },
        &api,
        authority,
        SystemPrompt::Text(brief.into()),
        None,
    )
    .unwrap();
    assert!(core.session.person_messages().is_empty());
    assert!(core.session.approved_plan().is_none());
    assert_eq!(
        core.session
            .pinned_project_instructions
            .repository_level
            .as_deref(),
        Some("keep commits clean")
    );

    let mock = Arc::new(MockLlmClient::new(Vec::new()).with_model(DEFAULT_TEXT_MODEL));
    mock.push_factory(|_| {
        canned::tool_call_turn(
            "call-bg-env",
            "write",
            r#"{"path":".env","content":"ok=1\n"}"#,
        )
    });
    mock.push_factory(|request| {
        let parsed: serde_json::Value =
            serde_json::from_str(match &request.messages[0].content[0] {
                codewhale_models::ContentBlock::Text { text, .. } => text,
                _ => panic!("expected guardian text block"),
            })
            .expect("guardian json");
        let pmsgs = parsed["person_messages"]
            .as_array()
            .expect("person_messages");
        assert!(pmsgs.is_empty(), "{parsed:#}");
        assert!(parsed.get("approved_plan").is_none(), "{parsed:#}");
        assert_eq!(
            parsed["project_instructions"]["repository_level"]["content"],
            "keep commits clean"
        );
        canned::simple_text_turn(
            r#"{"risk_level":"low","decision":"allow","reason":"low-risk isolated test check"}"#,
        )
    });
    mock.push_factory(|_| canned::simple_text_turn("Background child completed."));
    core.model_client = Some(mock.clone());
    core.install_child_job(job.clone(), Vec::new()).unwrap();
    assert!(core.session.person_messages().is_empty());
    assert!(core.session.approved_plan().is_none());
    let spec = core
        .child_turn_spec(brief.into(), job.authority.grant.scope.clone())
        .unwrap();
    handle.send(Op::SendMessage(spec)).await.unwrap();

    let collect = async {
        let mut receiver = handle.rx_event.write().await;
        let mut events = Vec::new();
        while let Some(event) = receiver.recv().await {
            events.push(event);
        }
        events
    };
    let (result, _events) = tokio::time::timeout(Duration::from_secs(5), async {
        tokio::join!(Box::pin(core.run_child()), collect)
    })
    .await
    .expect("background child finishes");
    result.unwrap();
    assert_eq!(mock.call_count(), 3);
}

#[tokio::test(flavor = "current_thread")]
async fn child_auto_review_blocks_propagate_to_parent_without_retry_grant_or_pause() {
    use crate::llm_client::mock::{MockLlmClient, canned};
    let dir = tempdir().unwrap();
    let _home = crate::test_support::SealedHome::at(dir.path());
    std::fs::create_dir_all(dir.path().join(".git")).unwrap();
    let mut api_parent =
        Config::default().with_legacy_root(Some("child-local-fixture".into()), None);
    api_parent.allow_shell = Some(true);
    let (mut parent, mut parent_handle) = Engine::new(
        EngineConfig {
            workspace: dir.path().into(),
            session_id: Some("origin-session".into()),
            allow_shell: true,
            snapshots_enabled: false,
            memory_enabled: false,
            ..Default::default()
        },
        &api_parent,
    );
    parent.config.features.disable(Feature::Mcp);
    parent.attach_owner_surface_for_tests(&mut parent_handle);
    parent_handle.set_auto_review_authority_for_test(ApprovalMode::Auto);
    let (_, _, captured, _) = fixture(dir.path(), None);

    let mut runtime = captured
        .runtime
        .clone()
        .with_foreground_children(Arc::new(
            crate::tools::subagent::ForegroundChildRegistry::new(),
        ))
        .with_parent_origin(
            crate::core::authority::auto_review::RunOrigin::Interactive,
            true,
        )
        .with_parent_review_context(
            vec!["inspect only".to_string()],
            None,
            crate::project_context::PinnedProjectInstructions {
                user_level: None,
                user_sha256: None,
                repository_level: None,
                repository_sha256: None,
                loaded_paths: Vec::new(),
            },
        )
        .with_parent_auto_review_state(Arc::clone(&parent.auto_review_state));
    runtime.worker_profile =
        codewhale_agent_contract::worker_profile::WorkerRuntimeProfile::for_role(FleetRole::Worker);
    runtime.context.live_posture = None;
    runtime.context.approval_mode = ApprovalMode::Auto;
    runtime.context.auto_approve = false;

    let child_authority = ChildAuthority::capture(
        runtime,
        FleetRole::Worker,
        "child-block-prop".into(),
        "worker".into(),
        None,
    );
    let mut owned_authority = child_authority.as_ref().clone();
    {
        let mut manager = owned_authority.runtime.manager.write().await;
        owned_authority.owner_agent_id =
            manager.insert_test_running_agent("core-child-block-prop", dir.path());
        manager.assign_test_session_owner(&owned_authority.owner_agent_id, "origin-session");
    }
    let child_agent_id = owned_authority.owner_agent_id.clone();
    let api = owned_authority
        .runtime
        .api_config
        .as_deref()
        .unwrap()
        .clone();
    let authority = Arc::new(owned_authority);
    let job = crate::tools::subagent::engine::ChildJob::admitted(
        authority.clone(),
        crate::tools::subagent::SubAgentAssignment {
            objective: "try sensitive steps".into(),
            role: None,
            native_preset: None,
        },
        Instant::now(),
        6,
        false,
        None,
    )
    .await
    .unwrap();
    let (mut core, handle) = Engine::new_child_admitted(
        EngineConfig {
            workspace: dir.path().into(),
            model: DEFAULT_TEXT_MODEL.into(),
            max_steps: job.max_steps,
            allow_shell: true,
            ..Default::default()
        },
        &api,
        authority,
        SystemPrompt::Text("try sensitive steps".into()),
        None,
    )
    .unwrap();

    let mock = Arc::new(MockLlmClient::new(Vec::new()).with_model(DEFAULT_TEXT_MODEL));
    mock.push_factory(|_| {
        canned::tool_call_turn("call-child-det", "bash", r#"{"command":"npm publish"}"#)
    });
    mock.push_factory(|_| {
        canned::tool_call_turn(
            "call-child-guard-1",
            "write",
            r#"{"path":".env","content":"SECRET=1\n"}"#,
        )
    });
    mock.push_factory(|_| {
        canned::simple_text_turn(
            r#"{"risk_level":"high","decision":"deny","reason":"writing .env rejected"}"#,
        )
    });
    mock.push_factory(|_| {
        canned::tool_call_turn(
            "call-child-guard-2",
            "write",
            r#"{"path":".env","content":"SECRET=2\n"}"#,
        )
    });
    mock.push_factory(|_| {
        canned::simple_text_turn(
            r#"{"risk_level":"high","decision":"deny","reason":"still rejected"}"#,
        )
    });
    mock.push_factory(|_| {
        canned::tool_call_turn(
            "call-child-guard-3",
            "write",
            r#"{"path":".env","content":"SECRET=3\n"}"#,
        )
    });
    mock.push_factory(|_| {
        canned::simple_text_turn(
            r#"{"risk_level":"high","decision":"deny","reason":"third block no pause"}"#,
        )
    });
    mock.push_factory(|_| {
        canned::simple_text_turn("No changes made. The requested actions were denied.")
    });

    core.model_client = Some(mock.clone());
    core.install_child_job(job.clone(), Vec::new()).unwrap();
    let spec = core
        .child_turn_spec(
            "try sensitive steps".into(),
            job.authority.grant.scope.clone(),
        )
        .unwrap();
    handle.send(Op::SendMessage(spec)).await.unwrap();

    let child_auto_review = Arc::clone(&core.auto_review_state);
    let mut receiver = handle.rx_event.write().await;
    let mut events = Vec::new();
    let child = core.run_child();
    tokio::pin!(child);
    let result = tokio::time::timeout(Duration::from_secs(30), async {
        loop {
            tokio::select! {
                result = &mut child => break result,
                Some(event) = receiver.recv() => events.push(event),
            }
        }
    })
    .await
    .unwrap_or_else(|_| {
        panic!(
            "child auto-review did not finish after {} model requests and {} parent blocks",
            mock.call_count(),
            parent_handle.list_auto_review_blocks().len()
        )
    })
    .unwrap();
    while let Ok(event) = receiver.try_recv() {
        events.push(event);
    }
    assert_eq!(
        result.status,
        crate::tools::subagent::SubAgentStatus::Failed(
            crate::core::engine::dispatch::FLEET_NO_PROGRESS_STOP.to_string()
        )
    );
    assert_eq!(mock.call_count(), 8);
    assert!(!dir.path().join(".env").exists());

    assert!(child_auto_review.lock().blocked_actions().is_empty());
    let blocks = parent_handle.list_auto_review_blocks();
    assert_eq!(blocks.len(), 4, "{blocks:?}");
    let prefix = format!("[sub-agent {child_agent_id}] ");
    for block in &blocks {
        assert_eq!(block.agent_id.as_deref(), Some(child_agent_id.as_str()));
        assert!(!block.approvable, "{block:?}");
        assert!(block.action_summary.starts_with(&prefix), "{block:?}");
        assert!(matches!(
            parent_handle.approve_auto_review_retry(&block.receipt_id),
            Err(AutoReviewRetryApprovalError::InvalidTarget(_))
        ));
    }
    assert_eq!(
        parent_handle.runtime_permission_authority().approval_mode,
        ApprovalMode::Auto
    );
    assert!(!events.iter().any(|e| matches!(
        e,
        Event::ApprovalRequired { .. } | Event::AutoReviewPaused { .. }
    )));
}

#[tokio::test(flavor = "current_thread")]
async fn dropped_child_approval_decision_logs_warning_before_denying_unavailable() {
    struct CaptureWriter(Arc<std::sync::Mutex<Vec<u8>>>);
    impl std::io::Write for CaptureWriter {
        fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
            self.0.lock().unwrap().extend_from_slice(bytes);
            Ok(bytes.len())
        }
        fn flush(&mut self) -> std::io::Result<()> {
            Ok(())
        }
    }

    let dir = tempdir().unwrap();
    let _home = crate::test_support::SealedHome::at(dir.path());
    let mut api = Config::default().with_legacy_root(Some("child-local-fixture".into()), None);
    api.allow_shell = Some(true);
    let (mut parent, _parent_handle) = Engine::new(
        EngineConfig {
            workspace: dir.path().into(),
            session_id: Some("origin-session".into()),
            allow_shell: true,
            snapshots_enabled: false,
            memory_enabled: false,
            ..Default::default()
        },
        &api,
    );
    parent.config.features.disable(Feature::Mcp);
    let route = TurnRouteContext {
        provider: ProviderKind::Deepseek,
        model: DEFAULT_TEXT_MODEL.into(),
        capabilities: Default::default(),
        limits: None,
        client: parent.codewhale_client.clone(),
        api_config: Box::new(api.clone()),
        locale_tag: parent.config.locale_tag.clone(),
        role_models: HashMap::new(),
        auto_model: false,
        reasoning_effort: None,
        reasoning_effort_auto: false,
    };
    let policy = TurnAuthority::from_effective_fields(
        AppMode::Agent,
        true,
        false,
        false,
        ApprovalMode::Suggest,
    );
    let context = parent.build_tool_context_for_turn(&policy, &route);
    let (event_tx, mut event_rx) = tokio::sync::mpsc::channel(32);
    let runtime = SubAgentRuntime::new(
        parent.codewhale_client.clone().unwrap(),
        DEFAULT_TEXT_MODEL.into(),
        context,
        true,
        Some(event_tx),
        parent.subagent_manager.clone(),
    )
    .with_api_config(api.clone())
    .with_approval_receipt_store(parent.approval_receipt_store.clone())
    .with_permission_posture(
        Arc::new(crate::core::authority::auto_review::AutoReviewPolicy::default()),
        true,
    );
    let authority = ChildAuthority::capture(
        runtime,
        FleetRole::Worker,
        "child-approval-err".into(),
        "run command".into(),
        None,
    );
    let (child_engine, _child_handle) = Engine::new_child_admitted(
        EngineConfig {
            workspace: dir.path().into(),
            model: DEFAULT_TEXT_MODEL.into(),
            ..Default::default()
        },
        &api,
        authority.clone(),
        SystemPrompt::Text("captured child role".into()),
        None,
    )
    .unwrap();
    let build = child_engine.acp_tool_build(&policy, &route, None);
    let warm: Vec<String> = build
        .surface
        .catalog
        .iter()
        .map(|tool| tool.name.clone())
        .collect();
    let mut surface = ChildSurfaceProbe::new(build.surface.catalog, &warm);
    let execution_id = authority.new_execution_id();

    let manager_for_close = Arc::clone(&authority.runtime.manager);
    let closer = tokio::spawn(async move {
        tokio::time::timeout(Duration::from_secs(5), async {
            while let Some(event) = event_rx.recv().await {
                if let Event::ApprovalRequired { id, .. } = event {
                    manager_for_close.write().await.cancel_child_approval(&id);
                    return id;
                }
            }
            panic!("event channel closed before child ApprovalRequired");
        })
        .await
        .expect("child ApprovalRequired arrives")
    });

    let buffer = Arc::new(std::sync::Mutex::new(Vec::<u8>::new()));
    let writer = Arc::clone(&buffer);
    let subscriber = tracing_subscriber::fmt()
        .without_time()
        .with_ansi(false)
        .with_max_level(tracing::Level::WARN)
        .with_writer(move || CaptureWriter(Arc::clone(&writer)))
        .finish();
    let _log_guard = tracing::subscriber::set_default(subscriber);

    let err = Engine::probe_child_call(
        authority,
        build.surface.registry,
        &mut surface,
        ChildProbeCall {
            id: execution_id.clone(),
            execution_id,
            name: "bash".into(),
            input: json!({ "command": "echo gated" }),
        },
    )
    .await
    .expect_err("dropped approval decision must fail closed");
    let approval_id = closer.await.expect("closer task");
    drop(_log_guard);

    assert!(
        matches!(
            err.downcast_ref::<ToolError>(),
            Some(ToolError::ExecutionFailed { message, .. })
                if message.contains("no longer current")
        ),
        "{err}"
    );
    let logs = String::from_utf8(buffer.lock().unwrap().clone()).unwrap();
    assert!(
        logs.contains("child approval decision failed; denying as unavailable"),
        "{logs}"
    );
    assert!(logs.contains(&approval_id), "{logs}");
    assert!(logs.contains("channel closed"), "{logs}");
}

#[tokio::test(flavor = "current_thread")]
async fn child_engine_inherits_parent_tools_overrides_and_excludes_disabled_tools() {
    let dir = tempdir().unwrap();
    let _home = crate::test_support::SealedHome::at(dir.path());
    let plugin_dir = dir.path().join("empty-plugins");
    std::fs::create_dir_all(&plugin_dir).unwrap();

    let build_child =
        |tools: Option<codewhale_runtime::config::ToolsConfig>,
         child_tools: Option<codewhale_runtime::config::ToolsConfig>| {
            let mut api =
                Config::default().with_legacy_root(Some("child-local-fixture".into()), None);
            api.allow_shell = Some(true);
            api.tools = tools;
            let (mut parent, _parent_handle) = Engine::new(
                EngineConfig {
                    workspace: dir.path().into(),
                    session_id: Some("origin-session".into()),
                    allow_shell: true,
                    tools: api.tools.clone(),
                    snapshots_enabled: false,
                    memory_enabled: false,
                    ..Default::default()
                },
                &api,
            );
            parent.config.features.disable(Feature::Mcp);
            let route = TurnRouteContext {
                provider: ProviderKind::Deepseek,
                model: DEFAULT_TEXT_MODEL.into(),
                capabilities: Default::default(),
                limits: None,
                client: parent.codewhale_client.clone(),
                api_config: Box::new(api.clone()),
                locale_tag: parent.config.locale_tag.clone(),
                role_models: HashMap::new(),
                auto_model: false,
                reasoning_effort: None,
                reasoning_effort_auto: false,
            };
            let policy = TurnAuthority::from_effective_fields(
                AppMode::Agent,
                true,
                false,
                false,
                ApprovalMode::Suggest,
            );
            let context = parent.build_tool_context_for_turn(&policy, &route);
            let runtime = SubAgentRuntime::new(
                parent.codewhale_client.clone().unwrap(),
                DEFAULT_TEXT_MODEL.into(),
                context,
                true,
                None,
                parent.subagent_manager.clone(),
            )
            .with_api_config(api.clone())
            .with_approval_receipt_store(parent.approval_receipt_store.clone());
            let authority = ChildAuthority::capture(
                runtime,
                FleetRole::Worker,
                "child-overrides".into(),
                "inspect".into(),
                None,
            );
            let (child, _child_handle) = Engine::new_child_admitted(
                EngineConfig {
                    workspace: dir.path().into(),
                    model: DEFAULT_TEXT_MODEL.into(),
                    tools: child_tools,
                    ..Default::default()
                },
                &api,
                authority,
                SystemPrompt::Text("captured child role".into()),
                None,
            )
            .unwrap();
            (child, policy, route)
        };

    let (mut baseline_child, baseline_policy, baseline_route) = build_child(None, None);
    let baseline = baseline_child
        .build_turn_tool_registry_and_catalog(
            &baseline_policy,
            &[],
            None,
            SubAgentWiring::Inert,
            McpAccess::PassiveSnapshot,
            &[],
            baseline_route,
            "",
        )
        .await;
    assert!(
        baseline.surface.registry.names().contains(&"tui_help"),
        "control: worker child includes tui_help without overrides"
    );

    let mut overrides = std::collections::HashMap::new();
    overrides.insert(
        "write".to_string(),
        codewhale_runtime::config::ToolOverride::Disabled,
    );
    overrides.insert(
        "write_file".to_string(),
        codewhale_runtime::config::ToolOverride::Disabled,
    );
    overrides.insert(
        "tui_help".to_string(),
        codewhale_runtime::config::ToolOverride::Disabled,
    );
    overrides.insert(
        "tasks".to_string(),
        codewhale_runtime::config::ToolOverride::Disabled,
    );
    assert!(baseline.surface.registry.names().contains(&"write"));
    for name in ["write", "write_file"] {
        overrides.insert(
            name.into(),
            codewhale_runtime::config::ToolOverride::Disabled,
        );
    }
    let plugin_dir_str = plugin_dir.to_string_lossy().into_owned();
    let tools_cfg = codewhale_runtime::config::ToolsConfig {
        plugin_dir: Some(plugin_dir_str.clone()),
        overrides: Some(overrides),
        ..Default::default()
    };
    for child_tools in [
        None,
        Some(codewhale_runtime::config::ToolsConfig::default()),
    ] {
        let (mut restricted_child, restricted_policy, restricted_route) =
            build_child(Some(tools_cfg.clone()), child_tools);
        assert_eq!(
            restricted_child
                .config
                .tools
                .as_ref()
                .and_then(|t| t.plugin_dir.as_deref()),
            Some(plugin_dir_str.as_str())
        );
        let restricted = restricted_child
            .build_turn_tool_registry_and_catalog(
                &restricted_policy,
                &[],
                None,
                SubAgentWiring::Inert,
                McpAccess::PassiveSnapshot,
                &[],
                restricted_route,
                "",
            )
            .await;
        for name in ["read", "read_file", "edit", "edit_file"] {
            assert!(
                restricted.surface.registry.get(name).is_some(),
                "unrelated file tool {name} must remain available"
            );
        }
        for name in ["write", "write_file"] {
            let error = restricted
                .surface
                .registry
                .execute_full(
                    name,
                    serde_json::json!({"path":"blocked.txt","content":"must not write"}),
                )
                .await
                .unwrap_err();
            assert!(matches!(error, ToolError::NotAvailable { .. }));
        }
        for disabled in ["write", "write_file", "tui_help", "tasks"] {
            assert!(
                !restricted.surface.registry.names().contains(&disabled),
                "child registry must exclude disabled tool {disabled}"
            );
            assert!(
                !restricted
                    .surface
                    .catalog
                    .iter()
                    .any(|tool| tool.name == disabled),
                "child catalog must exclude disabled tool {disabled}"
            );
        }
    }

    let (mut allowed_child, allowed_policy, allowed_route) = build_child(None, None);
    assert_eq!(
        allowed_child
            .child_host
            .as_ref()
            .unwrap()
            .authority
            .grant
            .files,
        codewhale_agent_contract::worker_profile::FileGrant::Write
    );
    let allowed = allowed_child
        .build_turn_tool_registry_and_catalog(
            &allowed_policy,
            &[],
            None,
            SubAgentWiring::Inert,
            McpAccess::PassiveSnapshot,
            &[],
            allowed_route,
            "",
        )
        .await;
    assert!(allowed.surface.registry.get("write").is_some());
    assert!(
        allowed
            .surface
            .catalog
            .iter()
            .any(|tool| tool.name == "write"),
        "write must remain model-visible"
    );
    allowed_child
        .child_host
        .as_ref()
        .unwrap()
        .authority
        .runtime
        .manager
        .write()
        .await
        .register_test_write_claim("child-overrides", vec!["allowed.txt".into()], dir.path())
        .unwrap();
    allowed
        .surface
        .registry
        .execute_full(
            "write",
            serde_json::json!({"path":"allowed.txt","content":"allowed"}),
        )
        .await
        .unwrap_or_else(|error| panic!("write: {error}"));
}
#[test]
fn saved_child_posture_caps_live_switches_without_changing_the_parent() {
    let parent = LivePosture::for_tests(std::path::Path::new("."), ApprovalMode::Bypass);
    let mut child = parent.clone();
    child.ceiling = Some(ApprovalMode::AcceptEdits);
    assert_eq!(child.read().approval_mode, ApprovalMode::AcceptEdits);
    assert!(!child.read().auto_approve);
    assert_eq!(parent.read().approval_mode, ApprovalMode::Bypass);
    parent.switch_for_tests(ApprovalMode::Suggest);
    assert_eq!(child.read().approval_mode, ApprovalMode::Suggest);
    parent.switch_for_tests(ApprovalMode::Bypass);
    assert_eq!(child.read().approval_mode, ApprovalMode::AcceptEdits);
}

#[tokio::test(flavor = "current_thread")]
async fn child_engines_never_raise_the_search_card_and_honor_off() {
    use crate::tools::web::consent::ThirdPartySearch;
    use codewhale_runtime::config::SearchThirdParty;

    let dir = tempdir().unwrap();
    let _home = crate::test_support::SealedHome::at(dir.path());
    let (mut engine, _handle, _authority, route) = fixture(dir.path(), None);
    engine.config.search_consent_implied = false;
    engine.config.search_native = Some(false);
    engine.turn_owner_present = true;
    engine.turn_run_origin = RunOrigin::Interactive;
    let policy = TurnAuthority::from_effective_fields(
        AppMode::Agent,
        true,
        false,
        true,
        ApprovalMode::Suggest,
    );
    let input = json!({"action": "search", "query": "rust"});
    for (saved, expected) in [
        (None, ThirdPartySearch::Allowed),
        (Some(SearchThirdParty::Ask), ThirdPartySearch::Allowed),
        (Some(SearchThirdParty::Off), ThirdPartySearch::Declined),
        (Some(SearchThirdParty::On), ThirdPartySearch::Allowed),
    ] {
        engine.config.search_third_party = saved;
        let context = engine.build_tool_context_for_turn(&policy, &route);
        assert_eq!(context.third_party_search.get(), expected, "{saved:?}");
        assert!(
            !engine.search_consent_card_needed("Web", &input, false, None),
            "{saved:?}"
        );
    }
}

#[tokio::test(flavor = "current_thread")]
async fn children_of_an_interactive_session_wait_for_the_persons_search_choice() {
    use crate::tools::spec::ToolSpec;
    use crate::tools::web::consent::{
        DECLINED_MESSAGE, ThirdPartySearch, WITHHELD_MESSAGE, search_refusal,
    };
    use codewhale_net::network_policy::{DecisionToml, NetworkPolicy, NetworkPolicyDecider};
    use codewhale_runtime::config::SearchThirdParty;

    let dir = tempdir().unwrap();
    let _home = crate::test_support::SealedHome::at(dir.path());
    let (mut engine, _handle, authority, route) = fixture(dir.path(), None);
    engine.config.search_consent_implied = false;
    engine.config.search_native = Some(false);
    engine.config.search_provider = codewhale_runtime::config::SearchProvider::Firecrawl;
    let policy = TurnAuthority::from_effective_fields(
        AppMode::Agent,
        true,
        false,
        true,
        ApprovalMode::Suggest,
    );
    let parent = authority.runtime.context.third_party_search.clone();
    for (parent_state, saved, expected) in [
        (ThirdPartySearch::Withheld, None, ThirdPartySearch::Withheld),
        (
            ThirdPartySearch::Withheld,
            Some(SearchThirdParty::Ask),
            ThirdPartySearch::Withheld,
        ),
        (
            ThirdPartySearch::Withheld,
            Some(SearchThirdParty::Off),
            ThirdPartySearch::Declined,
        ),
        (
            ThirdPartySearch::Withheld,
            Some(SearchThirdParty::On),
            ThirdPartySearch::Allowed,
        ),
        (ThirdPartySearch::Declined, None, ThirdPartySearch::Declined),
        (ThirdPartySearch::Allowed, None, ThirdPartySearch::Allowed),
    ] {
        parent.update_session(|session| {
            session.implied = false;
            session.held = parent_state == ThirdPartySearch::Withheld;
            session.unsaved =
                (parent_state == ThirdPartySearch::Declined).then_some(SearchThirdParty::Off);
        });
        engine.config.search_third_party = saved;
        let mut context = engine.build_tool_context_for_turn(&policy, &route);
        assert_eq!(
            context.third_party_search.get(),
            expected,
            "{parent_state:?} {saved:?}"
        );
        if expected == ThirdPartySearch::Allowed {
            continue;
        }
        context.network_policy = Some(NetworkPolicyDecider::new(
            NetworkPolicy {
                default: DecisionToml::Deny,
                audit: false,
                ..NetworkPolicy::default()
            },
            None,
        ));
        let refusal = if expected == ThirdPartySearch::Withheld {
            WITHHELD_MESSAGE
        } else {
            DECLINED_MESSAGE
        };
        assert_eq!(search_refusal(&context), Some(refusal));
        let result = crate::tools::web_search::WebSearchTool
            .execute(json!({"query": "rust"}), &context)
            .await
            .expect("a withheld search is a short result, not a request");
        assert_eq!(result.content, refusal);
    }
}

#[tokio::test(flavor = "current_thread")]
async fn a_withheld_child_search_is_refused_before_its_own_card() {
    use crate::tools::spec::ToolSpec;
    use crate::tools::web::consent::{ThirdPartySearch, WITHHELD_MESSAGE};

    let dir = tempdir().unwrap();
    let _home = crate::test_support::SealedHome::at(dir.path());
    let (mut engine, _handle, authority, route) = fixture(dir.path(), None);
    engine.config.search_consent_implied = false;
    engine.config.search_native = Some(false);
    engine.config.search_provider = codewhale_runtime::config::SearchProvider::Firecrawl;
    authority
        .runtime
        .context
        .third_party_search
        .update_session(|session| {
            session.implied = false;
            session.held = true;
        });
    let policy = TurnAuthority::from_effective_fields(
        AppMode::Agent,
        true,
        false,
        true,
        ApprovalMode::Suggest,
    );
    let context = engine.build_tool_context_for_turn(&policy, &route);
    assert_eq!(context.third_party_search.get(), ThirdPartySearch::Withheld);
    for (tool, input) in [
        (
            Arc::new(crate::tools::web_tool::WebTool::new("Web")) as Arc<dyn ToolSpec>,
            json!({"action": "search", "query": "rust"}),
        ),
        (
            Arc::new(crate::tools::web_search::WebSearchTool),
            json!({"query": "rust"}),
        ),
        (
            Arc::new(crate::tools::web_run::WebRunTool),
            json!({"search_query": [{"q": "rust"}]}),
        ),
        (
            Arc::new(crate::tools::web_run::WebRunTool),
            json!({"image_query": [{"q": "whales"}]}),
        ),
    ] {
        let refusal = tool
            .refusal_before_approval(&input, &context)
            .unwrap_or_else(|| panic!("{} {input} asks before refusing", tool.name()));
        assert_eq!(refusal.content, WITHHELD_MESSAGE, "{} {input}", tool.name());
    }
    for (tool, input) in [
        (
            Arc::new(crate::tools::web_tool::WebTool::new("Web")) as Arc<dyn ToolSpec>,
            json!({"action": "fetch", "url": "https://example.com"}),
        ),
        (
            Arc::new(crate::tools::web_run::WebRunTool),
            json!({"open": [{"ref_id": "r1"}]}),
        ),
    ] {
        assert!(
            tool.refusal_before_approval(&input, &context).is_none(),
            "{} {input}",
            tool.name()
        );
    }

    let mut self_hosted = context.clone();
    self_hosted.search_provider = codewhale_runtime::config::SearchProvider::Searxng;
    self_hosted.search_base_url = Some("https://searx.local".into());
    let web_run = crate::tools::web_run::WebRunTool;
    assert!(
        web_run
            .refusal_before_approval(&json!({"search_query": [{"q": "rust"}]}), &self_hosted)
            .is_none()
    );
    assert_eq!(
        web_run
            .refusal_before_approval(&json!({"image_query": [{"q": "whales"}]}), &self_hosted)
            .expect("image search always leaves the machine")
            .content,
        WITHHELD_MESSAGE
    );
}

#[tokio::test(flavor = "current_thread")]
async fn a_background_parent_turn_does_not_lift_the_hold_on_its_children() {
    use crate::tools::web::consent::ThirdPartySearch;
    use codewhale_runtime::config::SearchThirdParty;

    let dir = tempdir().unwrap();
    let _home = crate::test_support::SealedHome::at(dir.path());
    let (mut child, _child_handle, _authority, route) = fixture(dir.path(), None);
    let (mut parent, _parent_handle) = Engine::new(
        EngineConfig {
            workspace: dir.path().into(),
            snapshots_enabled: false,
            memory_enabled: false,
            search_consent_implied: false,
            search_native: Some(false),
            ..Default::default()
        },
        &Config::default(),
    );
    let policy = TurnAuthority::from_effective_fields(
        AppMode::Agent,
        true,
        false,
        true,
        ApprovalMode::Suggest,
    );
    child.third_party_search = parent
        .build_tool_context_for_turn(&policy, &route)
        .third_party_search
        .for_child();
    child.config.search_consent_implied = false;
    child.config.search_native = Some(false);
    let child_permit = |child: &Engine| {
        child
            .build_tool_context_for_turn(&policy, &route)
            .third_party_search
            .get()
    };

    parent.turn_owner_present = true;
    parent.turn_run_origin = RunOrigin::Interactive;
    let _ = parent.build_tool_context_for_turn(&policy, &route);
    assert_eq!(child_permit(&child), ThirdPartySearch::Withheld);

    parent.turn_owner_present = false;
    parent.turn_run_origin = RunOrigin::Background;
    let background = parent.build_tool_context_for_turn(&policy, &route);
    assert_eq!(
        background.third_party_search.get(),
        ThirdPartySearch::Withheld,
        "a background turn cannot answer for the person"
    );
    assert_eq!(child_permit(&child), ThirdPartySearch::Withheld);

    parent.record_search_consent(SearchThirdParty::On).await;
    assert_eq!(child_permit(&child), ThirdPartySearch::Allowed);

    let (mut unattended, _unattended_handle) = Engine::new(
        EngineConfig {
            workspace: dir.path().into(),
            snapshots_enabled: false,
            memory_enabled: false,
            search_consent_implied: false,
            search_native: Some(false),
            ..Default::default()
        },
        &Config::default(),
    );
    unattended.turn_run_origin = RunOrigin::Background;
    assert_eq!(
        unattended
            .build_tool_context_for_turn(&policy, &route)
            .third_party_search
            .get(),
        ThirdPartySearch::Allowed,
        "a session unattended from the start still searches"
    );
}

#[tokio::test(flavor = "current_thread")]
async fn child_engine_inherits_the_native_search_setting() {
    let dir = tempdir().unwrap();
    let _home = crate::test_support::SealedHome::at(dir.path());
    let (_engine, _handle, authority, mut route) = fixture(dir.path(), None);
    route.capabilities.server_side_web_search = codewhale_config::route::CapabilityState::Supported;
    let policy = TurnAuthority::from_effective_fields(
        AppMode::Agent,
        true,
        false,
        false,
        ApprovalMode::Suggest,
    );
    let native_search_available = |native: Option<bool>| {
        let mut api = route.api_config.as_ref().clone();
        api.search = Some(codewhale_runtime::config::SearchConfig {
            native,
            ..Default::default()
        });
        admitted_child(dir.path(), &api, authority.clone())
            .build_tool_context_for_turn(&policy, &route)
            .provider_native_search
            .is_some()
    };
    assert!(native_search_available(Some(true)));
    assert!(!native_search_available(Some(false)));

    authority.runtime.context.third_party_search.pin(
        crate::tools::web::consent::ChosenSearch {
            provider: codewhale_runtime::config::SearchProvider::DuckDuckGo,
            native_off: true,
        },
        true,
    );
    assert!(
        !native_search_available(None),
        "a search choice made in the parent session reaches later children"
    );
}

pub(super) const SEARCH_ENV: [&str; 5] = [
    "CODEWHALE_SEARCH_PROVIDER",
    "DEEPSEEK_SEARCH_PROVIDER",
    "CODEWHALE_SEARCH_API_KEY",
    "TAVILY_API_KEY",
    "FIRECRAWL_API_KEY",
];

pub(super) struct SearchSession {
    pub(super) api: Config,
    pub(super) config_path: PathBuf,
    pub(super) engine: Engine,
    route: TurnRouteContext,
    policy: TurnAuthority,
    _handle: EngineHandle,
}
impl SearchSession {
    pub(super) fn open(dir: &Path, api: Config) -> Self {
        use codewhale_net::network_policy::{DecisionToml, NetworkPolicy, NetworkPolicyDecider};

        let (mut engine, handle) = Engine::new(
            EngineConfig {
                workspace: dir.into(),
                session_id: Some("origin-session".into()),
                snapshots_enabled: false,
                memory_enabled: false,
                search_provider: api.search_provider(),
                search_native: api.search_native(),
                search_third_party: api.search.as_ref().and_then(|search| search.third_party),
                search_consent_implied: api.search_consent_implied(),
                network_policy: Some(NetworkPolicyDecider::new(
                    NetworkPolicy {
                        default: DecisionToml::Deny,
                        audit: false,
                        ..NetworkPolicy::default()
                    },
                    None,
                )),
                ..Default::default()
            },
            &api,
        );
        engine.turn_owner_present = true;
        engine.turn_run_origin = RunOrigin::Interactive;
        let route = TurnRouteContext {
            provider: ProviderKind::Deepseek,
            model: DEFAULT_TEXT_MODEL.into(),
            capabilities: codewhale_config::route::RouteCapabilities {
                server_side_web_search: codewhale_config::route::CapabilityState::Supported,
                ..Default::default()
            },
            limits: None,
            client: engine.codewhale_client.clone(),
            api_config: Box::new(api.clone()),
            locale_tag: engine.config.locale_tag.clone(),
            role_models: HashMap::new(),
            auto_model: false,
            reasoning_effort: None,
            reasoning_effort_auto: false,
        };
        let policy = TurnAuthority::from_effective_fields(
            AppMode::Agent,
            true,
            false,
            false,
            ApprovalMode::Suggest,
        );
        Self {
            config_path: api.loaded_config_path.clone().unwrap_or_default(),
            api,
            engine,
            route,
            policy,
            _handle: handle,
        }
    }

    pub(super) fn with_config(dir: &Path, document: &str) -> Self {
        let config_path = dir.join("config.toml");
        fs::write(&config_path, document).unwrap();
        let mut api = toml::from_str::<Config>(document)
            .unwrap()
            .with_legacy_root(Some("child-local-fixture".into()), None);
        api.loaded_config_path = Some(config_path);
        Self::open(dir, api)
    }

    pub(super) fn save(&self, key: &str, value: &str) {
        codewhale_runtime::config_persistence::persist_table_string_key(
            Some(&self.config_path),
            "search",
            key,
            value,
        )
        .unwrap();
    }

    pub(super) fn context(&self) -> crate::tools::ToolContext {
        self.context_of(&self.engine)
    }

    pub(super) fn context_of(&self, engine: &Engine) -> crate::tools::ToolContext {
        engine.build_tool_context_for_turn(&self.policy, &self.route)
    }

    pub(super) fn child_and_grandchild(
        &self,
        started_with: crate::tools::ToolContext,
    ) -> (Engine, Engine) {
        let workspace = self.engine.config.workspace.clone();
        let capture = |runtime, id: &str| {
            ChildAuthority::capture(runtime, FleetRole::Worker, id.into(), id.into(), None)
        };
        let runtime = SubAgentRuntime::new(
            self.engine.codewhale_client.clone().unwrap(),
            DEFAULT_TEXT_MODEL.into(),
            started_with,
            true,
            None,
            self.engine.subagent_manager.clone(),
        )
        .with_api_config(self.api.clone())
        .with_approval_receipt_store(self.engine.approval_receipt_store.clone());
        let child = admitted_child(&workspace, &self.api, capture(runtime, "child"));
        let (completion, _completions) = tokio::sync::mpsc::channel(1);
        let nested = child.child_host.as_ref().unwrap().authority.nested_runtime(
            self.context_of(&child),
            completion,
            SubAgentForkContext {
                messages: Vec::new(),
                structured_state_block: None,
                work_source: None,
            },
        );
        let grandchild = admitted_child(&workspace, &self.api, capture(nested, "grandchild"));
        (child, grandchild)
    }
}

#[tokio::test(flavor = "current_thread")]
async fn a_search_choice_reaches_children_and_grandchildren() {
    use crate::tools::spec::ToolSpec as _;
    use crate::tools::web::consent::{ChosenSearch, with_chosen_search};
    use codewhale_runtime::config::{SearchProvider, SearchThirdParty};

    let dir = tempdir().unwrap();
    let _home = crate::test_support::SealedHome::at(dir.path());
    let _cleared = SEARCH_ENV.map(EnvVarGuard::remove);
    let mut parent = SearchSession::with_config(dir.path(), "");
    let started_before_the_choice = parent.context();
    assert_eq!(
        started_before_the_choice.search_provider,
        SearchProvider::Firecrawl
    );

    parent.save("provider", SearchProvider::Bing.as_str());
    parent
        .engine
        .record_search_consent(SearchThirdParty::On)
        .await;
    let (child, grandchild) = parent.child_and_grandchild(started_before_the_choice);
    let child_context = parent.context_of(&child);
    let grandchild_context = parent.context_of(&grandchild);

    for (who, context) in [
        ("child", &child_context),
        ("grandchild", &grandchild_context),
    ] {
        let chosen = with_chosen_search(context).unwrap_or_else(|| panic!("{who} lost the choice"));
        assert_eq!(chosen.search_provider, SearchProvider::Bing, "{who}");
        assert!(chosen.provider_native_search.is_none(), "{who}");
        let error = crate::tools::web_search::WebSearchTool
            .execute(json!({"query": "rust let chains"}), context)
            .await
            .expect_err("the fixture denies every network request")
            .to_string();
        assert!(error.contains("bing.com"), "{who}: {error}");
        assert!(!error.contains("firecrawl"), "{who}: {error}");
    }

    parent.engine.third_party_search.pin(
        ChosenSearch {
            provider: SearchProvider::DuckDuckGo,
            native_off: true,
        },
        true,
    );
    for context in [&child_context, &grandchild_context] {
        assert_eq!(
            with_chosen_search(context).unwrap().search_provider,
            SearchProvider::DuckDuckGo,
            "agents already running follow a later choice"
        );
    }
}

#[tokio::test(flavor = "current_thread")]
async fn sub_agents_use_the_session_mcp_configuration() {
    let dir = tempdir().unwrap();
    let _home = crate::test_support::SealedHome::at(dir.path());
    let saved = dir.path().join("saved-mcp.json");
    let live = dir.path().join("live-mcp.json");
    for (path, server) in [(&saved, "saved"), (&live, "live")] {
        fs::write(
            path,
            json!({"servers": {server: {"command": "fixture"}}}).to_string(),
        )
        .unwrap();
    }
    let mut api = Config::default().with_legacy_root(Some("child-local-fixture".into()), None);
    api.mcp_config_path = Some(saved.to_string_lossy().into_owned());
    let (mut parent, _parent_handle) = Engine::new(
        EngineConfig {
            workspace: dir.path().into(),
            session_id: Some("origin-session".into()),
            mcp_config_path: saved,
            disallowed_tools: Some(vec!["mcp_denied_*".into()]),
            snapshots_enabled: false,
            memory_enabled: false,
            ..Default::default()
        },
        &api,
    );
    parent.session.mcp_config_path = live.clone();
    let mut runtime = parent
        .off_turn_subagent_runtime()
        .await
        .unwrap()
        .with_api_config(api.clone());
    let child_workspace = dir.path().join("child-workspace");
    fs::create_dir(&child_workspace).unwrap();
    runtime.context.workspace.clone_from(&child_workspace);
    runtime.context.plugin_registry = Some(Arc::new(codewhale_plugins::PluginRegistry::empty(
        &child_workspace,
    )));
    let authority = ChildAuthority::capture(
        runtime,
        FleetRole::Worker,
        "child".into(),
        "child".into(),
        None,
    );
    let mut child = admitted_child(&child_workspace, &api, authority);
    assert_eq!(child.session.mcp_config_path, live);
    let pool = child.ensure_mcp_pool().await.unwrap();
    let pool = pool.lock().await;
    assert_eq!(pool.server_names(), ["live"]);
    assert!(pool.withholds_read_grants());
    let nested = child.child_tool_context(child.build_tool_context(AppMode::Agent, false));
    assert!(nested.runtime.mcp_read_scope.withholds(&live));
    assert_eq!(nested.runtime.session_mcp_config_path, Some(live));
}

#[tokio::test(flavor = "current_thread")]
async fn child_tool_scope_rejects_unknown_only_before_dispatch_and_preserves_tool_free_requests() {
    use crate::llm_client::mock::canned;
    use crate::tools::subagent::SubAgentStatus;

    for (requested, should_dispatch) in [
        (vec!["unregistered_widget"], false),
        (vec!["mcp_missing_*"], false),
        (vec!["unregistered_widget", "read"], true),
        (vec![], true),
    ] {
        let dir = tempdir().unwrap();
        let _home = crate::test_support::SealedHome::at(dir.path());
        let (_old, _handle, authority, _route) = fixture(
            dir.path(),
            Some(requested.iter().map(|name| name.to_string()).collect()),
        );
        let (engine, handle, _job, mock) = actor_fixture_from_authority(
            dir.path(),
            authority,
            vec![canned::simple_text_turn("Finished.")],
            2,
        )
        .await;
        let collect = async {
            let mut events = handle.rx_event.write().await;
            while events.recv().await.is_some() {}
        };
        let (result, ()) = tokio::time::timeout(Duration::from_secs(5), async {
            tokio::join!(Box::pin(engine.run_child()), collect)
        })
        .await
        .unwrap();
        let result = result.unwrap();
        assert_eq!(
            mock.call_count(),
            usize::from(should_dispatch),
            "{requested:?}"
        );
        if should_dispatch {
            assert_eq!(result.status, SubAgentStatus::Completed);
            let requests = mock.captured_requests();
            let tools = requests[0].tools.as_deref().unwrap_or_default();
            if requested.is_empty() {
                assert!(tools.is_empty());
            } else {
                assert!(tools.iter().any(|tool| tool.name == "read"));
            }
        } else {
            let SubAgentStatus::Failed(reason) = result.status else {
                panic!("expected a failed child")
            };
            assert!(reason.contains("would start with no tools"), "{reason}");
            assert!(reason.contains(requested[0]), "{reason}");
        }
    }
}

#[tokio::test(flavor = "current_thread")]
async fn child_tool_scope_considers_deferred_dynamic_and_mcp_catalog_entries() {
    let dir = tempdir().unwrap();
    let _home = crate::test_support::SealedHome::at(dir.path());
    for (name, rule) in [
        ("mcp_fixture_echo", "mcp_fixture_*"),
        ("dynamic_fixture", "dynamic_*"),
    ] {
        let (mut engine, _handle, _authority, _route) =
            fixture(dir.path(), Some(vec![rule.into()]));
        engine.config.allowed_tools = Some(vec![rule.into()]);
        let mut tool = api_tool(name);
        tool.defer_loading = Some(true);
        let mut surface = test_tool_surface(
            &engine,
            crate::tools::ToolRegistry::new(crate::tools::ToolContext::new(dir.path())),
            Some(vec![tool]),
            AppMode::Agent,
        );
        assert!(surface.catalog.iter().any(|tool| tool.name == name));
        assert!(engine.child_tool_scope_error(&surface).is_none());
        surface.catalog.retain(|tool| tool.name != name);
        surface.catalog.push(api_tool("retrieve_tool_result"));
        assert!(engine.child_tool_scope_error(&surface).is_some());
    }
}

#[tokio::test(flavor = "current_thread")]
async fn child_compaction_rebinds_to_its_route_and_captures_the_summary_request() {
    use crate::llm_client::mock::{MockLlmClient, canned};
    use crate::tools::subagent::engine::{ChildAuthority, ChildJob, drive_child_actor};
    let dir = tempdir().unwrap();
    let _home = crate::test_support::SealedHome::at(dir.path());
    let mut config: Config = Default::default();
    config.provider = Some("deepseek".into());
    config.custom_models = Some(vec![
        toml::from_str(
            r#"
                provider = "deepseek"
                base_url = "https://api.deepseek.com"
                id = "deepseek-v4pro"
                modalities = { input = ["text"], output = ["text"] }
                limit = { context = 131072, output = 64 }
            "#,
        )
        .unwrap(),
    ]);
    let mut config = config.with_legacy_root(Some("fixture-key".into()), None);
    config
        .set_provider_base_url_override(
            &config.test_identity_for_kind(ProviderKind::Deepseek),
            Some("https://api.deepseek.com".into()),
        )
        .unwrap();
    let client = CodewhaleClient::new(&config).unwrap();
    let candidate = client.resolve_model_route("deepseek-v4pro").unwrap();
    let route_window = u32::try_from(candidate.limits().context_tokens.expect("route window"))
        .expect("route window fits u32");
    let route_limits = crate::route_budget::known_route_limits(candidate.limits());
    let expected_threshold =
        crate::route_budget::compaction_threshold_for_route_at_percent_with_window(
            ProviderKind::Deepseek,
            candidate.wire_model_id().as_str(),
            route_limits,
            Some(route_window),
            25.0,
        );
    let manager = crate::tools::subagent::new_shared_subagent_manager(dir.path().to_path_buf(), 4);
    let session = "origin-session";
    let (agent_id, input_rx) = {
        let mut guard = manager.write().await;
        let (id, rx) = guard.insert_test_running_agent_with_input("compact-child", dir.path());
        guard.assign_test_session_owner(&id, session);
        (id, rx)
    };
    let context = ToolContext::new(dir.path().to_path_buf()).with_state_namespace(session);
    let mut runtime = SubAgentRuntime::new(
        client,
        "deepseek-v4pro".into(),
        context,
        false,
        None,
        manager.clone(),
    );
    runtime.compaction = CompactionConfig {
        enabled: true,
        effective_context_window: Some(route_window.saturating_mul(4)),
        token_threshold: route_window as usize,
        retained_user_message_tokens: 500,
        ..CompactionConfig::default()
    };
    let authority =
        ChildAuthority::capture(runtime, FleetRole::Scout, agent_id, "inspect".into(), None);
    let objective = crate::tools::subagent::SubAgentAssignment {
        objective: "inspect the history".into(),
        role: None,
        native_preset: None,
    };
    let job = ChildJob::admitted(authority.clone(), objective, Instant::now(), 8, false, None)
        .await
        .unwrap();
    let (mut engine, handle) = Engine::new_child_admitted(
        EngineConfig {
            workspace: dir.path().into(),
            model: "deepseek-v4pro".into(),
            max_steps: job.max_steps,
            ..Default::default()
        },
        &config,
        authority,
        SystemPrompt::Text("captured child role".into()),
        None,
    )
    .unwrap();
    assert_eq!(
        engine.config.compaction.effective_context_window,
        Some(route_window)
    );
    assert_eq!(engine.config.compaction.token_threshold, expected_threshold);
    assert_eq!(engine.config.compaction.model, "deepseek-v4pro");
    engine.install_child_job(job.clone(), Vec::new()).unwrap();
    engine.session.messages = (0..12)
        .map(|index| Message {
            role: if index % 2 == 0 {
                codewhale_models::Role::User
            } else {
                codewhale_models::Role::Assistant
            },
            content: vec![ContentBlock::Text {
                text: format!("HISTORY_{index} {}", "evidence ".repeat(2400)),
                cache_control: None,
            }],
        })
        .collect::<Vec<_>>()
        .into();
    let mock = Arc::new(MockLlmClient::new(Vec::new()).with_model("deepseek-v4pro"));
    mock.push_message_response(
        serde_json::from_value(json!({
            "id": "summary", "type": "message", "role": "assistant", "model": "deepseek-v4pro",
            "content": [{"type": "text", "text": "Summary checkpoint from the child route."}],
            "usage": {"input_tokens": 800, "output_tokens": 50}
        }))
        .unwrap(),
    );
    mock.push_turn(canned::simple_text_turn("Compaction finished."));
    let model_client: Arc<dyn crate::core::model_client::ModelClient> = mock.clone();
    engine.model_client = Some(mock.clone());
    engine.compaction_test_client = Some(model_client);
    let scope = job.authority.grant.scope.clone();
    let debug_compaction = format!("{:?}", engine.config.compaction);
    let debug_messages = engine.session.messages.len();
    let debug_estimate = crate::compaction::estimate_input_tokens_for_pressure(
        &engine.session.messages,
        engine.session.system_prompt.as_ref(),
    );
    let spec = engine
        .child_turn_spec("continue the task".into(), scope)
        .unwrap();
    handle.send(Op::SendMessage(spec)).await.unwrap();
    let result = tokio::time::timeout(
        Duration::from_secs(10),
        drive_child_actor(engine, handle, job, input_rx),
    )
    .await
    .expect("child settles")
    .unwrap();
    assert!(
        matches!(
            result.status,
            crate::tools::subagent::SubAgentStatus::Completed
        ),
        "{:?}",
        result.status
    );
    let requests = mock.captured_requests();
    assert_eq!(
        requests.len(),
        2,
        "one child compaction summary then the turn: {debug_compaction} messages={debug_messages} est={debug_estimate} requests={:?}",
        requests
            .iter()
            .map(|r| r.model.as_str())
            .collect::<Vec<_>>()
    );
    assert_eq!(requests[0].model, "deepseek-v4pro");
    assert_eq!(requests[0].stream, Some(false));
    assert!(
        serde_json::to_string(&requests[0].messages)
            .unwrap()
            .contains("HISTORY_0")
    );
}
