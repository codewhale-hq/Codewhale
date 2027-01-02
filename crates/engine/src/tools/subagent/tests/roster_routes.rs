//! Consumer regressions for operator-visible routes (#5915/#5955).
use super::*;

#[tokio::test]
async fn roster_matches_actual_start_receipts_and_refreshes_live_role_defaults() {
    let _env = crate::test_support::lock_test_env();
    let root = tempdir().unwrap();
    let (client, calls, _, _) = delayed_chat_client(Duration::ZERO, "done").await;
    let config = {
        let __cw_config_init_0_0 = Some(codewhale_runtime::config::SubagentsConfig {
            worker_model: Some("deepseek-v4-flash".into()),
            ..Default::default()
        });
        let mut __cw_config_init_0_value: codewhale_runtime::config::Config = Default::default();
        __cw_config_init_0_value.subagents = __cw_config_init_0_0;
        __cw_config_init_0_value
    }
    .with_legacy_root(Some("test-key".into()), Some(client.base_url().into()));
    let manager = new_shared_subagent_manager(root.path().to_path_buf(), 8);
    let context = ToolContext::new(root.path()).with_state_namespace("roster-route-consumer");
    let mut runtime = SubAgentRuntime::new(
        client,
        "deepseek-v4-pro".into(),
        context.clone(),
        false,
        None,
        manager.clone(),
    )
    .with_api_config(config);
    runtime
        .role_models
        .insert("general".into(), "deepseek-v4-pro".into());
    let tool = AgentTool::new(manager.clone(), runtime);
    let query = tool
        .execute(json!({"action":"roster"}), &context)
        .await
        .unwrap();
    let roster: Value = serde_json::from_str(&query.content).unwrap();
    assert_eq!(
        calls.load(Ordering::SeqCst),
        0,
        "discovery must not send inference"
    );
    let rows = roster["members"].as_array().unwrap();
    assert_eq!(rows.len(), 8);
    assert_eq!(
        rows[0]["route"]["model"], "deepseek-v4-flash",
        "live config supersedes launch default"
    );
    assert!(
        rows.iter()
            .any(|row| row["route"]["reachability"] == "configured"),
        "a role on the session's own route is configured"
    );
    for row in rows {
        assert!(row["route"].is_object(), "route missing: {row}");
        let pinned = row["route"]["model"] == rows[0]["route"]["model"];
        assert_eq!(
            row["route"]["reachability"],
            if pinned {
                "configured_unprobed"
            } else {
                "configured"
            }
        );
        assert_eq!(row["route"]["verified_access"], false);
        let note = row["route"]["reachability_note"]
            .as_str()
            .unwrap_or_default();
        if pinned {
            assert!(note.contains("not probed during roster discovery"), "{row}");
        } else {
            assert!(note.contains("active session route"), "{row}");
        }
        let role = row["role"].as_str().unwrap();
        let mut request = json!({"action":"start", "type":role, "prompt":"Say done."});
        if role == "custom" {
            request["allowed_tools"] = json!(["Read"]);
        }
        let started = tool.execute(request, &context).await.unwrap();
        let metadata = started.metadata.as_ref().unwrap();
        let receipt = &metadata["child_route"];
        for (discovery, dispatch) in [
            ("provider", "provider_id"),
            ("model", "model_id"),
            ("reasoning_effort", "effective_reasoning"),
            ("source", "route_source"),
        ] {
            assert_eq!(
                row["route"][discovery], receipt[dispatch],
                "{role}: {discovery}"
            );
        }
        manager
            .write()
            .await
            .cancel_agent(metadata["agent_id"].as_str().unwrap())
            .unwrap();
    }
}

#[tokio::test]
async fn roster_preserves_unknown_and_non_metered_costs_and_invalid_role_errors() {
    let _env = crate::test_support::lock_test_env();
    let _live = crate::provider_lake::lock_live_snapshot();
    crate::provider_lake::clear_live_snapshot();
    for (provider, model, vendor, expected_cost, reason) in [
        ("deepseek", "deepseek-v4-flash", None, "paid", None),
        (
            "openrouter",
            "qwen/qwen3.7-plus",
            Some("cerebras"),
            "unknown",
            Some("routing_dependent_price"),
        ),
        (
            "ollama",
            "fixture-local-model",
            None,
            "not_money_metered",
            Some("not_money_metered"),
        ),
    ] {
        let root = tempdir().unwrap();
        let mut config = {
            let __cw_config_init_1_0 = Some(provider.into());
            let mut __cw_config_init_1_value: codewhale_runtime::config::Config =
                Default::default();
            __cw_config_init_1_value.provider = __cw_config_init_1_0;
            __cw_config_init_1_value
        };
        let selected = config
            .provider_config_for_mut(
                &config.test_identity_for_kind(ProviderKind::parse(provider).unwrap()),
            )
            .unwrap();
        selected.api_key = Some("roster-private-fixture-key".into());
        selected.model = Some(model.into());
        selected.vendor = vendor.map(str::to_string);
        let client = CodewhaleClient::new(&config).unwrap();
        let manager = new_shared_subagent_manager(root.path().to_path_buf(), 1);
        let runtime = SubAgentRuntime::new(
            client,
            model.into(),
            ToolContext::new(root.path()),
            false,
            None,
            manager,
        )
        .with_api_config(config);
        let row =
            resolved_role_roster_entry(&runtime, &spawn_roster(&runtime), &FleetRole::Worker).await;
        assert_eq!(
            row["route"]["cost_class"], expected_cost,
            "{provider}: {row}"
        );
        assert_eq!(row["route"]["unpriced_reason"], json!(reason));
        assert!(!row.to_string().contains("roster-private-fixture-key"));
    }
    let mut runtime = stub_runtime();
    runtime
        .role_models
        .insert("general".into(), "invalid\nmodel".into());
    let row =
        resolved_role_roster_entry(&runtime, &spawn_roster(&runtime), &FleetRole::Worker).await;
    assert!(row["route"].is_null());
    assert!(row["route_error"].as_str().is_some());
    let other =
        resolved_role_roster_entry(&runtime, &spawn_roster(&runtime), &FleetRole::Reviewer).await;
    assert!(
        other["route"].is_object(),
        "one bad role must not hide other routes: {other}"
    );
}

#[tokio::test]
async fn advertised_task_route_overrides_reach_start_and_foreign_models_fail_before_admission() {
    let _env = crate::test_support::lock_test_env();
    let root = tempdir().unwrap();
    let (client, _, _, _) = delayed_chat_client(Duration::ZERO, "done").await;
    let config = <codewhale_runtime::config::Config as Default>::default()
        .with_legacy_root(Some("test-key".into()), Some(client.base_url().into()));
    let manager = new_shared_subagent_manager(root.path().to_path_buf(), 2);
    let context = ToolContext::new(root.path()).with_state_namespace("explicit-task-route");
    let runtime = SubAgentRuntime::new(
        client,
        "deepseek-v4-flash".into(),
        context.clone(),
        false,
        None,
        manager.clone(),
    )
    .with_api_config(config);
    let tool = AgentTool::new(manager.clone(), runtime);
    let schema = tool.input_schema();
    for field in ["model", "model_strength", "thinking"] {
        assert!(schema["properties"].get(field).is_some());
    }
    let started = tool.execute(json!({"action":"start", "type":"explore", "prompt":"Say done.", "model":"deepseek-v4-pro", "model_strength":"faster", "thinking":"high"}), &context).await.unwrap();
    let metadata = started.metadata.as_ref().unwrap();
    let receipt = &metadata["child_route"];
    assert_eq!(receipt["model_id"], "deepseek-v4-pro");
    assert_eq!(receipt["route_source"], "task.model");
    assert_eq!(receipt["effective_reasoning"], "high");
    manager
        .write()
        .await
        .cancel_agent(metadata["agent_id"].as_str().unwrap())
        .unwrap();
    let error = tool.execute(json!({"action":"start", "type":"explore", "prompt":"Say done.", "model":"claude-fable-5"}), &context).await.unwrap_err();
    assert!(error.to_string().contains("provider"), "{error}");
}

struct ProjectProfilesGuard(bool);
impl ProjectProfilesGuard {
    fn enabled() -> Self {
        let previous = crate::fleet::roster::project_agent_profiles_enabled();
        crate::fleet::roster::set_project_agent_profiles_enabled(true);
        Self(previous)
    }
}
impl Drop for ProjectProfilesGuard {
    fn drop(&mut self) {
        crate::fleet::roster::set_project_agent_profiles_enabled(self.0);
    }
}

#[tokio::test]
async fn saved_profile_discovery_and_actual_start_share_current_instructions_route_and_trust() {
    let _env = crate::test_support::lock_test_env();
    let root = tempdir().unwrap();
    let _home = crate::test_support::EnvVarGuard::set("CODEWHALE_HOME", root.path().join("state"));
    let _project = ProjectProfilesGuard::enabled();
    crate::test_support::trust_workspace(root.path());
    let profile_dir = root.path().join(".codewhale/agents");
    std::fs::create_dir_all(&profile_dir).unwrap();
    let profile = profile_dir.join("bug-hunter.toml");
    let (client, calls, bodies, _) = delayed_chat_client(Duration::ZERO, "done").await;
    let config = {
        let __cw_config_init_3_0 = Some(codewhale_runtime::config::SubagentsConfig {
            explorer_model: Some("invalid\nrole-default".into()),
            ..Default::default()
        });
        let mut __cw_config_init_3_value: codewhale_runtime::config::Config = Default::default();
        __cw_config_init_3_value.subagents = __cw_config_init_3_0;
        __cw_config_init_3_value
    }
    .with_legacy_root(Some("test-key".into()), Some(client.base_url().into()));
    let manager = new_shared_subagent_manager(root.path().to_path_buf(), 2);
    let context = ToolContext::new(root.path()).with_state_namespace("saved-profile-consumer");
    let runtime = SubAgentRuntime::new(
        client,
        "deepseek-v4-flash".into(),
        context.clone(),
        false,
        None,
        manager.clone(),
    )
    .with_api_config(config);
    let tool = AgentTool::new(manager.clone(), runtime);
    for (model, instruction) in [
        ("deepseek-v4-pro", "Inspect only changed parser branches."),
        ("deepseek-v4-flash", "Inspect the new queue consumer."),
    ] {
        std::fs::write(&profile, format!("id = \"bug-hunter\"\nbase_role = \"scout\"\nmodel = \"{model}\"\nreasoning_effort = \"high\"\npersona = \"{instruction}\"\n")).unwrap();
        let before = calls.load(Ordering::SeqCst);
        let discovered = tool
            .execute(json!({"action":"roster"}), &context)
            .await
            .unwrap();
        assert_eq!(
            calls.load(Ordering::SeqCst),
            before,
            "roster must never infer"
        );
        let roster: Value = serde_json::from_str(&discovered.content).unwrap();
        let row = roster["profiles"]
            .as_array()
            .unwrap()
            .iter()
            .find(|row| row["member_id"] == "bug-hunter")
            .unwrap();
        assert_eq!(row["route"]["model"], model);
        assert_eq!(row["route"]["reasoning_effort"], "high");
        let started = tool
            .execute(
                json!({"profile":"bug-hunter", "prompt":"Inspect the assigned slice."}),
                &context,
            )
            .await
            .unwrap();
        let meta = started.metadata.as_ref().unwrap();
        let receipt = &meta["child_route"];
        assert_eq!(receipt["resolved_profile_id"], "bug-hunter");
        assert_eq!(receipt["profile_origin"], "project");
        assert_eq!(receipt["model_id"], row["route"]["model"]);
        assert_eq!(
            receipt["effective_reasoning"],
            row["route"]["reasoning_effort"]
        );
        assert_eq!(receipt["route_source"], "agent_profile.model");
        tokio::time::timeout(Duration::from_secs(5), async {
            while calls.load(Ordering::SeqCst) == before {
                tokio::time::sleep(Duration::from_millis(10)).await;
            }
        })
        .await
        .expect("local provider receives the saved profile prompt");
        let body = bodies.lock().unwrap().last().unwrap().clone();
        assert!(
            body.to_string().contains(instruction),
            "saved instructions must reach the actual request"
        );
        let id = meta["agent_id"].as_str().unwrap();
        let mut guard = manager.write().await;
        let worker = guard.worker_records.get(id).unwrap();
        assert!(
            worker
                .spec
                .launch_manifest
                .as_ref()
                .unwrap()
                .prompt
                .contains(instruction)
        );
        assert!(!worker.spec.runtime_profile.permissions.write);
        if guard.agents[id].status == SubAgentStatus::Running {
            guard.cancel_agent(id).unwrap();
        }
    }
    for (project_profiles, trusted) in [(false, true), (true, false)] {
        crate::fleet::roster::set_project_agent_profiles_enabled(project_profiles);
        codewhale_runtime::config::set_workspace_trust(root.path(), trusted).unwrap();
        let error = tool
            .execute(
                json!({"profile":"bug-hunter", "prompt":"Inspect."}),
                &context,
            )
            .await
            .unwrap_err();
        assert!(
            error.to_string().contains("Unknown Fleet role/profile"),
            "project_profiles={project_profiles} trusted={trusted}: {error}"
        );
    }
}

#[tokio::test]
async fn saved_provider_pin_reaches_actual_request_and_conflicts_fail_before_admission() {
    let _env = crate::test_support::lock_test_env();
    let root = tempdir().unwrap();
    let _home = crate::test_support::EnvVarGuard::set("CODEWHALE_HOME", root.path().join("state"));
    let _project = ProjectProfilesGuard::enabled();
    crate::test_support::trust_workspace(root.path());
    let profile_dir = root.path().join(".codewhale/agents");
    std::fs::create_dir_all(&profile_dir).unwrap();
    std::fs::write(profile_dir.join("router-review.toml"), "id = \"router-review\"\nbase_role = \"reviewer\"\nprovider = \"openrouter\"\nmodel = \"qwen/qwen3.7-plus\"\nreasoning_effort = \"low\"\n").unwrap();
    let (client, calls, bodies, _) = delayed_chat_client(Duration::ZERO, "done").await;
    let mut config = <codewhale_runtime::config::Config as Default>::default()
        .with_legacy_root(Some("test-key".into()), Some(client.base_url().into()));
    let router = config
        .provider_config_for_mut(&config.test_identity_for_kind(ProviderKind::Openrouter))
        .unwrap();
    router.api_key = Some("test-router-key".into());
    router.base_url = Some(client.base_url().into());
    router.vendor = Some("cerebras".into());
    let manager = new_shared_subagent_manager(root.path().to_path_buf(), 2);
    let context = ToolContext::new(root.path()).with_state_namespace("saved-provider-consumer");
    let runtime = SubAgentRuntime::new(
        client,
        "deepseek-v4-flash".into(),
        context.clone(),
        false,
        None,
        manager.clone(),
    )
    .with_api_config(config);
    let tool = AgentTool::new(manager.clone(), runtime);
    for extra in [
        json!({"model":"deepseek-v4-pro"}),
        json!({"model_strength":"faster"}),
        json!({"type":"builder"}),
    ] {
        let mut input = json!({"profile":"router-review", "prompt":"Inspect."});
        input
            .as_object_mut()
            .unwrap()
            .extend(extra.as_object().unwrap().clone());
        assert!(tool.execute(input, &context).await.is_err());
    }
    assert!(manager.read().await.agents.is_empty());
    assert_eq!(calls.load(Ordering::SeqCst), 0);
    let discovered = tool
        .execute(json!({"action":"roster"}), &context)
        .await
        .unwrap();
    let roster: Value = serde_json::from_str(&discovered.content).unwrap();
    let row = roster["profiles"]
        .as_array()
        .unwrap()
        .iter()
        .find(|row| row["member_id"] == "router-review")
        .unwrap();
    assert_eq!(row["route"]["provider"], "openrouter");
    assert_eq!(row["route"]["openrouter_vendor"], "cerebras");
    assert_eq!(row["route"]["cost_class"], "unknown");
    let started = tool
        .execute(
            json!({"profile":"router-review", "prompt":"Say done.", "thinking":"high"}),
            &context,
        )
        .await
        .unwrap();
    let meta = started.metadata.as_ref().unwrap();
    assert_eq!(meta["child_route"]["provider_id"], "openrouter");
    assert_eq!(meta["child_route"]["model_id"], "qwen/qwen3.7-plus");
    assert_eq!(meta["child_route"]["effective_reasoning"], "high");
    tokio::time::timeout(Duration::from_secs(5), async {
        while calls.load(Ordering::SeqCst) == 0 {
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await
    .expect("local provider fixture receives child request");
    let body = bodies.lock().unwrap()[0].clone();
    assert_eq!(body["model"], "qwen/qwen3.7-plus");
    assert_eq!(body["provider"]["order"], json!(["cerebras"]));
    assert_eq!(body["provider"]["allow_fallbacks"], false);
    assert!(
        !serde_json::to_string(meta)
            .unwrap()
            .contains("test-router-key")
    );
    let id = meta["agent_id"].as_str().unwrap();
    if manager.read().await.agents[id].status == SubAgentStatus::Running {
        manager.write().await.cancel_agent(id).unwrap();
    }
}

#[tokio::test]
async fn saved_profile_cannot_widen_parent_posture_or_depth_and_missing_provider_fails_closed() {
    let _env = crate::test_support::lock_test_env();
    let root = tempdir().unwrap();
    let _home = crate::test_support::EnvVarGuard::set("CODEWHALE_HOME", root.path().join("state"));
    let (client, calls, _, _) = delayed_chat_client(Duration::ZERO, "done").await;
    let mut profile = codewhale_config::FleetProfile::default();
    profile.role.name = "builder".into();
    profile.model = Some("deepseek-v4-flash".into());
    profile.delegation.max_spawn_depth = Some(0);
    profile.permissions.allow_shell = true;
    profile.permissions.trust = true;
    let mut config = <codewhale_runtime::config::Config as Default>::default()
        .with_legacy_root(Some("test-key".into()), Some(client.base_url().into()));
    let mut fleet = codewhale_config::FleetConfigToml::default();
    fleet
        .profiles
        .insert("bounded-builder".into(), profile.clone());
    profile.provider = Some("unconfigured-private-route".into());
    fleet.profiles.insert("missing-route".into(), profile);
    config.fleet = Some(fleet);
    let manager = new_shared_subagent_manager(root.path().to_path_buf(), 2);
    let context = ToolContext::new(root.path()).with_state_namespace("saved-profile-ceiling");
    let mut runtime = SubAgentRuntime::new(
        client,
        "deepseek-v4-flash".into(),
        context.clone(),
        false,
        None,
        manager.clone(),
    )
    .with_api_config(config);
    runtime.worker_profile = WorkerRuntimeProfile::for_role(FleetRole::Scout);
    runtime.worker_profile.shell = ShellPolicy::None;
    let tool = AgentTool::new(manager.clone(), runtime);
    assert!(
        tool.execute(
            json!({"profile":"missing-route", "prompt":"Inspect."}),
            &context
        )
        .await
        .is_err()
    );
    assert!(manager.read().await.agents.is_empty());
    assert_eq!(calls.load(Ordering::SeqCst), 0);
    let started = tool
        .execute(
            json!({"profile":"bounded-builder", "prompt":"Inspect only.", "max_depth":2}),
            &context,
        )
        .await
        .unwrap();
    let id = started.metadata.as_ref().unwrap()["agent_id"]
        .as_str()
        .unwrap();
    let mut guard = manager.write().await;
    let worker = guard.worker_records.get(id).unwrap();
    assert!(!worker.spec.runtime_profile.permissions.write);
    assert_eq!(worker.spec.runtime_profile.shell, ShellPolicy::None);
    assert_eq!(worker.spec.runtime_profile.max_spawn_depth, 1);
    assert_eq!(worker.spec.runtime_profile.spawn_depth, 1);
    assert!(!worker.spec.runtime_profile.can_spawn_child());
    guard.cancel_agent(id).unwrap();
}

#[tokio::test]
async fn selected_fleet_capability_and_broken_selection_refuse_actual_start() {
    use crate::fleet::store::{FleetFile, FleetScope, save_fleet, set_selected};
    let _env = crate::test_support::lock_test_env();
    let root = tempdir().unwrap();
    let _home = crate::test_support::EnvVarGuard::set("CODEWHALE_HOME", root.path().join("state"));
    let (client, calls, _, _) = delayed_chat_client(Duration::ZERO, "done").await;
    let config = <codewhale_runtime::config::Config as Default>::default()
        .with_legacy_root(Some("test-key".into()), Some(client.base_url().into()));
    let mut fleet = FleetFile::new("Capability fixture".into(), None).unwrap();
    fleet.members.push(serde_json::from_value(json!({
        "id":"visual-review", "role":"reviewer", "provider":"deepseek", "model":"deepseek-v4-flash", "requires":["vision"]
    })).unwrap());
    let path = save_fleet(&fleet, FleetScope::Workspace, root.path()).unwrap();
    crate::test_support::trust_workspace(root.path());
    set_selected(&fleet.name, FleetScope::Workspace, root.path()).unwrap();
    let manager = new_shared_subagent_manager(root.path().to_path_buf(), 1);
    let context =
        ToolContext::new(root.path()).with_state_namespace("selected-capability-consumer");
    let runtime = SubAgentRuntime::new(
        client,
        "deepseek-v4-flash".into(),
        context.clone(),
        false,
        None,
        manager.clone(),
    )
    .with_api_config(config);
    let tool = AgentTool::new(manager.clone(), runtime);
    let error = tool
        .execute(
            json!({"profile":"visual-review", "prompt":"Inspect image."}),
            &context,
        )
        .await
        .unwrap_err();
    assert!(error.to_string().contains("requires vision"), "{error}");
    assert!(manager.read().await.agents.is_empty());
    assert_eq!(calls.load(Ordering::SeqCst), 0);
    std::fs::write(path, "this is not a Fleet document").unwrap();
    let error = tool
        .execute(json!({"type":"reviewer", "prompt":"Inspect."}), &context)
        .await
        .unwrap_err();
    assert!(error.to_string().contains("Selected"), "{error}");
    assert!(manager.read().await.agents.is_empty());
    assert_eq!(calls.load(Ordering::SeqCst), 0);
}

#[tokio::test]
async fn selected_models_reach_exact_provider_and_off_list_refuses_before_admission() {
    use crate::fleet::store::{FleetFile, FleetScope, save_fleet, set_selected};
    let _env = crate::test_support::lock_test_env();
    let root = tempdir().unwrap();
    let _home = crate::test_support::EnvVarGuard::set("CODEWHALE_HOME", root.path().join("state"));
    let _openai_key = crate::test_support::EnvVarGuard::remove("OPENAI_API_KEY");
    let (client, calls, bodies, _) = delayed_chat_client(Duration::ZERO, "done").await;
    let mut config = <codewhale_runtime::config::Config as Default>::default()
        .with_legacy_root(Some("test-key".into()), Some(client.base_url().into()));
    let router = config
        .provider_config_for_mut(&config.test_identity_for_kind(ProviderKind::Openrouter))
        .unwrap();
    router.api_key = Some("test-router-key".into());
    router.base_url = Some(client.base_url().into());
    router.vendor = Some("cerebras".into());
    let mut fleet = FleetFile::new("Selected routes".into(), None).unwrap();
    fleet.members.push(serde_json::from_value(json!({
        "id":"review-choice", "role":"reviewer", "provider":"openrouter", "model":"qwen/qwen3.7-plus"
    })).unwrap());
    save_fleet(&fleet, FleetScope::Workspace, root.path()).unwrap();
    crate::test_support::trust_workspace(root.path());
    set_selected(&fleet.name, FleetScope::Workspace, root.path()).unwrap();
    let manager = new_shared_subagent_manager(root.path().to_path_buf(), 4);
    let context = ToolContext::new(root.path()).with_state_namespace("shortlist-consumer");
    let runtime = SubAgentRuntime::new(
        client,
        "deepseek-v4-flash".into(),
        context.clone(),
        false,
        None,
        manager.clone(),
    )
    .with_api_config(config);
    let tool = AgentTool::new(manager.clone(), runtime);
    let roster = tool
        .execute(json!({"action":"roster"}), &context)
        .await
        .unwrap();
    let rows: Value = serde_json::from_str(&roster.content).unwrap();
    assert_eq!(rows["model_total_count"], 1);
    assert_eq!(
        rows["models"][0]["selector"]["model"],
        "openrouter/qwen/qwen3.7-plus"
    );
    assert_eq!(rows["models"][0]["route"]["provider"], "openrouter");
    assert_eq!(rows["models"][0]["route"]["openrouter_vendor"], "cerebras");
    assert_eq!(
        rows["models"][0]["route"]["reachability"],
        "configured_unprobed"
    );
    assert_eq!(rows["models"][0]["route"]["verified_access"], false);
    assert!(rows["models"][0]["route"]["readiness"].is_string());
    assert_eq!(
        rows["models"][0]["route"]["reachability_note"],
        "configured route; readiness key saved · not checked; not probed during roster discovery"
    );
    assert_eq!(calls.load(Ordering::SeqCst), 0, "discovery must not infer");
    let error = tool
        .execute(
            json!({"type":"explore", "model":"deepseek-v4-pro", "prompt":"Inspect."}),
            &context,
        )
        .await
        .unwrap_err();
    assert!(
        error.to_string().contains("outside the selected Fleet"),
        "{error}"
    );
    assert!(
        error.to_string().contains("openrouter/qwen/qwen3.7-plus"),
        "{error}"
    );
    assert!(
        error.to_string().contains("deepseek/deepseek-v4-flash"),
        "{error}"
    );
    assert!(manager.read().await.agents.is_empty());
    assert_eq!(calls.load(Ordering::SeqCst), 0);
    let started = tool
        .execute(
            json!({"type":"explore", "model":"openrouter/qwen/qwen3.7-plus", "prompt":"Say done."}),
            &context,
        )
        .await
        .unwrap();
    let meta = started.metadata.as_ref().unwrap();
    assert_eq!(meta["child_route"]["provider_id"], "openrouter");
    assert_eq!(meta["child_route"]["model_id"], "qwen/qwen3.7-plus");
    assert!(
        meta["child_route"]["resolved_profile_id"].is_null(),
        "model choice does not invent a saved profile"
    );
    tokio::time::timeout(Duration::from_secs(5), async {
        while calls.load(Ordering::SeqCst) == 0 {
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await
    .expect("local fixture receives selected model request");
    let body = bodies.lock().unwrap()[0].clone();
    assert_eq!(body["model"], "qwen/qwen3.7-plus");
    assert_eq!(body["provider"]["order"], json!(["cerebras"]));
    assert_eq!(body["provider"]["allow_fallbacks"], false);
    let id = meta["agent_id"].as_str().unwrap();
    if manager.read().await.agents[id].status == SubAgentStatus::Running {
        manager.write().await.cancel_agent(id).unwrap();
    }
    let session = tool
        .execute(
            json!({"type":"explore", "model":"deepseek/deepseek-v4-flash", "prompt":"Say done."}),
            &context,
        )
        .await
        .unwrap();
    assert_eq!(
        session.metadata.as_ref().unwrap()["child_route"]["provider_id"],
        "deepseek"
    );
    let id = session.metadata.as_ref().unwrap()["agent_id"]
        .as_str()
        .unwrap();
    if manager.read().await.agents[id].status == SubAgentStatus::Running {
        manager.write().await.cancel_agent(id).unwrap();
    }
    fleet.members.clear();
    save_fleet(&fleet, FleetScope::Workspace, root.path()).unwrap();
    let empty = tool
        .execute(json!({"action":"roster"}), &context)
        .await
        .unwrap();
    let rows: Value = serde_json::from_str(&empty.content).unwrap();
    assert_eq!(
        rows["model_total_count"], 0,
        "live removal must not preserve stale choices"
    );
    let started = tool
        .execute(
            json!({"type":"explore", "model":"openrouter/qwen/qwen3.7-plus", "prompt":"Say done."}),
            &context,
        )
        .await
        .unwrap();
    let meta = started.metadata.as_ref().unwrap();
    assert_eq!(meta["child_route"]["provider_id"], "openrouter");
    let id = meta["agent_id"].as_str().unwrap();
    if manager.read().await.agents[id].status == SubAgentStatus::Running {
        manager.write().await.cancel_agent(id).unwrap();
    }
    let error = tool
        .execute(
            json!({"type":"explore", "model":"openai/qwen/qwen3.7-plus", "prompt":"Inspect."}),
            &context,
        )
        .await
        .unwrap_err();
    assert!(error.to_string().contains("has no credential"), "{error}");
}

#[tokio::test]
async fn shortlisted_model_on_multiple_providers_requires_exact_selector() {
    use crate::fleet::store::{FleetFile, FleetScope, save_fleet, set_selected};
    let _env = crate::test_support::lock_test_env();
    let root = tempdir().unwrap();
    let _home = crate::test_support::EnvVarGuard::set("CODEWHALE_HOME", root.path().join("state"));
    let (client, calls, _, fixture_config) = delayed_chat_client(Duration::ZERO, "done").await;
    let mut fleet = FleetFile::new("Ambiguous routes".into(), None).unwrap();
    for (id, provider) in [("review-a", "openrouter"), ("review-b", "openai")] {
        fleet.members.push(
            serde_json::from_value(json!({
                "id":id, "role":"reviewer", "provider":provider, "model":"shared-wire-model"
            }))
            .unwrap(),
        );
    }
    save_fleet(&fleet, FleetScope::Workspace, root.path()).unwrap();
    crate::test_support::trust_workspace(root.path());
    set_selected(&fleet.name, FleetScope::Workspace, root.path()).unwrap();
    let manager = new_shared_subagent_manager(root.path().to_path_buf(), 1);
    let context = ToolContext::new(root.path()).with_state_namespace("ambiguous-model-consumer");
    let runtime = SubAgentRuntime::new(
        client,
        "deepseek-v4-flash".into(),
        context.clone(),
        false,
        None,
        manager.clone(),
    )
    .with_api_config(fixture_config);
    let tool = AgentTool::new(manager.clone(), runtime);
    let error = tool
        .execute(
            json!({"type":"explore", "model":"shared-wire-model", "prompt":"Inspect."}),
            &context,
        )
        .await
        .unwrap_err();
    assert!(error.to_string().contains("multiple providers"), "{error}");
    assert!(manager.read().await.agents.is_empty());
    assert_eq!(calls.load(Ordering::SeqCst), 0);
}

fn write_restart_route_config(path: &std::path::Path, base_url: &str, role_pins: &str) {
    std::fs::write(
        path,
        format!(
            r#"
provider = "deepseek"
model = "deepseek-v4-flash"
api_key = "fixture-key"
base_url = "{base_url}"

[providers.ReviewerRoute]
kind = "openai-compatible"
api_key = "fixture-review-key"
base_url = "{base_url}"
model = "fixture-review-model"

[providers.OtherRoute]
kind = "openai-compatible"
api_key = "fixture-other-key"
base_url = "{base_url}"
model = "fixture-review-model"

{role_pins}
"#
        ),
    )
    .unwrap();
}

async fn assert_admitted_route(
    manager: &SharedSubAgentManager,
    started: &crate::tools::spec::ToolResult,
    expected: Value,
) -> String {
    let content: Value = serde_json::from_str(&started.content).unwrap();
    let metadata = started.metadata.as_ref().unwrap();
    let receipt = &metadata["child_route"];
    assert_eq!(&content["child_route"], receipt);
    for (field, value) in expected.as_object().unwrap() {
        assert_eq!(&receipt[field], value, "admitted {field}: {receipt}");
    }
    let id = metadata["agent_id"].as_str().unwrap().to_string();
    let manager = manager.read().await;
    let spec = &manager.worker_records[&id].spec;
    assert_eq!(serde_json::to_value(&spec.child_route).unwrap(), *receipt);
    assert_eq!(spec.model, receipt["model_id"].as_str().unwrap());
    assert_eq!(spec.agent_type.as_str(), receipt["canonical_role"]);
    assert_eq!(manager.agents[&id].model, spec.model);
    let manifest = spec
        .launch_manifest
        .as_ref()
        .expect("persisted launch authority");
    assert_eq!(manifest.child_id, id);
    assert_eq!(manifest.profile, spec.runtime_profile);
    assert_eq!(manifest.profile.role, spec.agent_type);
    assert_eq!(
        manifest.profile.model,
        codewhale_agent_contract::worker_profile::ModelRoute::Fixed(spec.model.clone())
    );
    assert_eq!(
        manifest.profile.provider.as_deref(),
        receipt["provider_id"].as_str()
    );
    assert_eq!(
        manifest.profile.reasoning_effort.as_deref(),
        receipt["effective_reasoning"].as_str()
    );
    id
}

async fn wait_for_queued_child(mailbox: &mut MailboxReceiver, id: &str) {
    tokio::time::timeout(Duration::from_secs(2), async {
        loop {
            let envelope = mailbox.recv().await.expect("child progress channel");
            if matches!(envelope.message, MailboxMessage::Progress { agent_id, status }
                if agent_id == id && status.contains("queued"))
            {
                break;
            }
        }
    })
    .await
    .expect("actual child reaches the held launch gate");
}

#[tokio::test]
async fn fleet_editor_save_reload_reaches_type_only_admission_without_a_model_request() {
    use crate::fleet::store::{FleetFile, FleetScope, save_fleet, set_selected};

    let _env = crate::test_support::lock_test_env();
    let root = tempdir().unwrap();
    let _home = crate::test_support::EnvVarGuard::set("CODEWHALE_HOME", root.path().join("state"));
    let _project = ProjectProfilesGuard::enabled();
    let (fixture_client, calls, bodies, _) = delayed_chat_client(Duration::ZERO, "done").await;
    let _provider = crate::test_support::EnvVarGuard::set("CODEWHALE_PROVIDER", "deepseek");
    let _endpoint =
        crate::test_support::EnvVarGuard::set("CODEWHALE_BASE_URL", fixture_client.base_url());
    let _model = crate::test_support::EnvVarGuard::set("CODEWHALE_MODEL", "deepseek-v4-flash");
    let config_path = root.path().join("config.toml");
    write_restart_route_config(&config_path, fixture_client.base_url(), "");
    let mut fleet = FleetFile::new("Editor restart acceptance".into(), None).unwrap();
    fleet.members.push(
        serde_json::from_value(json!({
            "id":"review-pin", "role":"reviewer", "instructions":"SAVED_REVIEW_INSTRUCTION",
            "provider":"ReviewerRoute", "model":"fixture-review-model", "reasoning":"off",
            "shortlist":false
        }))
        .unwrap(),
    );
    save_fleet(&fleet, FleetScope::Workspace, root.path()).unwrap();
    crate::test_support::trust_workspace(root.path());
    set_selected(&fleet.name, FleetScope::Workspace, root.path()).unwrap();

    drop(fixture_client);

    // Restart from the ordinary file loader; no old UI state or runtime roster survives.
    let reloaded = codewhale_plugins::providers::load_config(Some(config_path), None).unwrap();
    let client = CodewhaleClient::new(&reloaded).unwrap();
    let manager = new_shared_subagent_manager(root.path().to_path_buf(), 1);
    let gate = manager.read().await.launch_gate.clone();
    let held_permit = gate.acquire().await;
    let (mailbox, mut mailbox_rx) = Mailbox::new(CancellationToken::new());
    let context = ToolContext::new(root.path()).with_state_namespace("fleet-editor-restarted");
    let mut runtime = SubAgentRuntime::new(
        client,
        "deepseek-v4-flash".into(),
        context.clone(),
        false,
        None,
        manager.clone(),
    )
    .with_api_config(reloaded);
    runtime.mailbox = Some(mailbox);
    let loaded_roster = spawn_roster(&runtime);
    let loaded_pin = loaded_roster
        .members()
        .iter()
        .find(|member| member.id == "review-pin")
        .unwrap();
    assert_eq!(loaded_pin.profile.reasoning_effort.as_deref(), Some("off"));
    let tool = AgentTool::new(manager.clone(), runtime);
    for extra in [
        json!({"model":"OtherRoute/fixture-review-model"}),
        json!({"model_strength":"faster"}),
    ] {
        let mut request = json!({"type":"reviewer", "prompt":"Review without execution."});
        request
            .as_object_mut()
            .unwrap()
            .extend(extra.as_object().unwrap().clone());
        assert!(tool.execute(request, &context).await.is_err());
        assert!(manager.read().await.agents.is_empty());
        assert!(manager.read().await.worker_records.is_empty());
        assert_eq!(calls.load(Ordering::SeqCst), 0);
    }
    let started = tool
        .execute(
            json!({"type":"reviewer", "prompt":"Review without execution."}),
            &context,
        )
        .await
        .unwrap();
    let id = assert_admitted_route(
        &manager,
        &started,
        json!({
            "requested_type":"reviewer", "requested_profile":null,
            "resolved_profile_id":"review-pin", "profile_origin":"project",
            "canonical_role":"reviewer", "provider_id":"ReviewerRoute",
            "model_id":"fixture-review-model", "route_source":"agent_profile.model",
        "requested_reasoning":"inherit", "effective_reasoning":"off"
        }),
    )
    .await;
    assert!(
        manager.read().await.worker_records[&id]
            .spec
            .launch_manifest
            .as_ref()
            .unwrap()
            .prompt
            .contains("SAVED_REVIEW_INSTRUCTION")
    );
    wait_for_queued_child(&mut mailbox_rx, &id).await;
    assert_eq!(calls.load(Ordering::SeqCst), 0);
    assert!(bodies.lock().unwrap().is_empty());
    let requested = manager.write().await.cancel_agent(&id).unwrap();
    let settled = settle_requested_child(&manager, requested).await;
    assert_eq!(
        settled.status,
        SubAgentStatus::Cancelled,
        "settled={settled:?}"
    );
    assert_eq!(
        manager.read().await.agents[&id].status,
        SubAgentStatus::Cancelled
    );
    drop(held_permit);
}

#[tokio::test]
async fn reloaded_manual_role_pin_and_explicit_profile_keep_distinct_shortlist_receipts() {
    use crate::fleet::store::{FleetFile, FleetScope, save_fleet, set_selected};
    let _env = crate::test_support::lock_test_env();
    let root = tempdir().unwrap();
    let _home = crate::test_support::EnvVarGuard::set("CODEWHALE_HOME", root.path().join("state"));
    let _project = ProjectProfilesGuard::enabled();
    let (fixture_client, calls, bodies, _) = delayed_chat_client(Duration::ZERO, "done").await;
    let _provider = crate::test_support::EnvVarGuard::set("CODEWHALE_PROVIDER", "deepseek");
    let _endpoint =
        crate::test_support::EnvVarGuard::set("CODEWHALE_BASE_URL", fixture_client.base_url());
    let _model = crate::test_support::EnvVarGuard::set("CODEWHALE_MODEL", "deepseek-v4-flash");
    let config_path = root.path().join("config.toml");
    write_restart_route_config(
        &config_path,
        fixture_client.base_url(),
        r#"
[subagents.models]
reviewer = "deepseek-v4-flash"
default = "deepseek-v4-pro"
[subagents.roles.reviewer]
model = "deepseek-v4-pro"
"#,
    );
    let mut fleet = FleetFile::new("Manual pin precedence".into(), None).unwrap();
    for member in [
        json!({"id":"review-choice", "shortlist":true, "provider":"ReviewerRoute", "model":"fixture-review-model"}),
        // Off stays distinct from the default on this generic custom route.
        json!({"id":"review-pin", "role":"reviewer", "provider":"ReviewerRoute", "model":"fixture-review-model", "reasoning":"off"}),
    ] {
        fleet.members.push(serde_json::from_value(member).unwrap());
    }
    save_fleet(&fleet, FleetScope::Workspace, root.path()).unwrap();
    crate::test_support::trust_workspace(root.path());
    set_selected(&fleet.name, FleetScope::Workspace, root.path()).unwrap();
    let config = codewhale_plugins::providers::load_config(Some(config_path), None).unwrap();
    let overrides = config.subagent_model_overrides();
    assert_eq!(overrides["reviewer"].model, "deepseek-v4-pro");
    assert_eq!(overrides["reviewer"].provider, None);
    let client = CodewhaleClient::new(&config).unwrap();
    let manager = new_shared_subagent_manager(root.path().to_path_buf(), 1);
    let gate = manager.read().await.launch_gate.clone();
    let held_permit = gate.acquire().await;
    let (mailbox, mut mailbox_rx) = Mailbox::new(CancellationToken::new());
    let context = ToolContext::new(root.path()).with_state_namespace("manual-role-restarted");
    let mut runtime = SubAgentRuntime::new(
        client,
        "deepseek-v4-flash".into(),
        context.clone(),
        false,
        None,
        manager.clone(),
    )
    .with_api_config(config);
    runtime.mailbox = Some(mailbox);
    let loaded_roster = spawn_roster(&runtime);
    let loaded_pin = loaded_roster
        .members()
        .iter()
        .find(|member| member.id == "review-pin")
        .unwrap();
    assert_eq!(loaded_pin.profile.reasoning_effort.as_deref(), Some("off"));
    let tool = AgentTool::new(manager.clone(), runtime);
    let result = tool
        .execute(json!({"action":"roster"}), &context)
        .await
        .unwrap();
    let roster: Value = serde_json::from_str(&result.content).unwrap();
    let model = roster["models"]
        .as_array()
        .unwrap()
        .iter()
        .find(|row| row["selector"]["model"] == "ReviewerRoute/fixture-review-model")
        .expect("shortlisted model row");
    assert_eq!(model["route"]["provider"], "ReviewerRoute");
    assert_eq!(model["route"]["model"], "fixture-review-model");
    assert_ne!(model["route"]["source"], "role.pin");
    for role in ["general", "reviewer"] {
        let row = roster["members"]
            .as_array()
            .unwrap()
            .iter()
            .find(|row| row["role"] == role)
            .unwrap();
        assert_eq!(row["route"]["model"], "deepseek-v4-pro");
        assert_eq!(row["route"]["source"], "role.pin");
    }
    for extra in [
        json!({"model":"ReviewerRoute/fixture-review-model"}),
        json!({"model_strength":"faster"}),
    ] {
        let mut request = json!({"type":"reviewer", "prompt":"Review."});
        request
            .as_object_mut()
            .unwrap()
            .extend(extra.as_object().unwrap().clone());
        assert!(tool.execute(request, &context).await.is_err());
        assert!(manager.read().await.agents.is_empty());
        assert!(manager.read().await.worker_records.is_empty());
    }
    for (request, expected) in [
        (
            json!({"type":"reviewer", "prompt":"Review."}),
            json!({
                "requested_profile":null, "resolved_profile_id":null,
                "provider_id":"deepseek", "model_id":"deepseek-v4-pro", "route_source":"role.pin"
            }),
        ),
        (
            json!({"type":"reviewer", "model":"deepseek/deepseek-v4-pro", "prompt":"Review."}),
            json!({
                "requested_profile":null, "resolved_profile_id":null,
                "provider_id":"deepseek", "model_id":"deepseek-v4-pro", "route_source":"role.pin"
            }),
        ),
        (
            json!({"profile":"member:review-pin", "prompt":"Review."}),
            json!({
                "requested_profile":"member:review-pin", "resolved_profile_id":"review-pin",
                "provider_id":"ReviewerRoute", "model_id":"fixture-review-model",
                "canonical_role":"reviewer", "requested_reasoning":"inherit",
                "effective_reasoning":"off", "route_source":"agent_profile.model"
            }),
        ),
        (
            json!({"profile":"member:review-pin", "thinking":"low", "prompt":"Review."}),
            json!({
                "requested_profile":"member:review-pin", "resolved_profile_id":"review-pin",
                "provider_id":"ReviewerRoute", "model_id":"fixture-review-model",
                "canonical_role":"reviewer", "requested_reasoning":"low",
                "effective_reasoning":"high", "route_source":"agent_profile.model"
            }),
        ),
    ] {
        let started = tool.execute(request, &context).await.unwrap();
        let id = assert_admitted_route(&manager, &started, expected).await;
        wait_for_queued_child(&mut mailbox_rx, &id).await;
        assert_eq!(calls.load(Ordering::SeqCst), 0);
        assert!(bodies.lock().unwrap().is_empty());
        let requested = manager.write().await.cancel_agent(&id).unwrap();
        let settled = settle_requested_child(&manager, requested).await;
        assert_eq!(
            settled.status,
            SubAgentStatus::Cancelled,
            "settled={settled:?}"
        );
        assert_eq!(
            manager.read().await.agents[&id].status,
            SubAgentStatus::Cancelled
        );
    }
    drop(held_permit);
}

#[tokio::test]
async fn loaded_structured_role_routes_bind_exact_providers_and_legacy_namespaces_stay_opaque() {
    let _env = crate::test_support::lock_test_env();
    for (
        name,
        parent_provider,
        parent_model,
        declaration,
        pin_provider,
        pin_model,
        admitted_provider,
    ) in [
        (
            "structured-route",
            "deepseek",
            "deepseek-v4-flash",
            "[subagents.roles.reviewer]\nmodel = \"ReviewerRoute/fixture-review-model\"",
            Some("ReviewerRoute"),
            "fixture-review-model",
            Some("ReviewerRoute"),
        ),
        (
            "unknown-route",
            "deepseek",
            "deepseek-v4-flash",
            "[subagents.roles.reviewer]\nmodel = \"MissingRoute/fixture-review-model\"",
            Some("MissingRoute"),
            "fixture-review-model",
            None,
        ),
        (
            "legacy-namespace",
            "openrouter",
            "deepseek/deepseek-v4-flash",
            "[subagents.models]\nreviewer = \"deepseek/deepseek-v4-pro\"",
            None,
            "deepseek/deepseek-v4-pro",
            Some("openrouter"),
        ),
    ] {
        let root = tempdir().unwrap();
        let _home =
            crate::test_support::EnvVarGuard::set("CODEWHALE_HOME", root.path().join("state"));
        let (fixture_client, calls, bodies, _) = delayed_chat_client(Duration::ZERO, "done").await;
        let _provider =
            crate::test_support::EnvVarGuard::set("CODEWHALE_PROVIDER", parent_provider);
        let _endpoint =
            crate::test_support::EnvVarGuard::set("CODEWHALE_BASE_URL", fixture_client.base_url());
        let _model = crate::test_support::EnvVarGuard::set("CODEWHALE_MODEL", parent_model);
        let config_path = root.path().join("config.toml");
        // `deepseek` is a real configured provider as well as the legacy wire
        // namespace. The old map must not reinterpret that namespace as a pin.
        let declarations = format!(
            r#"
[providers.deepseek]
api_key = "fixture-deepseek-key"
base_url = "{base_url}"
model = "deepseek-v4-flash"
[providers.openrouter]
api_key = "fixture-router-key"
base_url = "{base_url}"
model = "deepseek/deepseek-v4-flash"
{declaration}
"#,
            base_url = fixture_client.base_url()
        );
        write_restart_route_config(&config_path, fixture_client.base_url(), &declarations);
        let config = codewhale_plugins::providers::load_config(Some(config_path), None).unwrap();
        let overrides = config.subagent_model_overrides();
        assert_eq!(
            overrides["reviewer"].provider.as_deref(),
            pin_provider,
            "{name}"
        );
        assert_eq!(overrides["reviewer"].model, pin_model, "{name}");
        assert_eq!(
            config.active_provider_identity().unwrap().key.as_str(),
            parent_provider
        );
        let client = CodewhaleClient::new(&config).unwrap();
        let manager = new_shared_subagent_manager(root.path().to_path_buf(), 1);
        let gate = manager.read().await.launch_gate.clone();
        let held_permit = gate.acquire().await;
        let (mailbox, mut mailbox_rx) = Mailbox::new(CancellationToken::new());
        let context = ToolContext::new(root.path()).with_state_namespace(name);
        let mut runtime = SubAgentRuntime::new(
            client,
            parent_model.into(),
            context.clone(),
            false,
            None,
            manager.clone(),
        )
        .with_api_config(config);
        runtime.mailbox = Some(mailbox);
        let tool = AgentTool::new(manager.clone(), runtime);
        let roster_result = tool
            .execute(json!({"action":"roster"}), &context)
            .await
            .unwrap();
        let roster: Value = serde_json::from_str(&roster_result.content).unwrap();
        let row = roster["members"]
            .as_array()
            .unwrap()
            .iter()
            .find(|row| row["role"] == "reviewer")
            .unwrap();
        let request = json!({"type":"reviewer", "prompt":"Review before model execution."});
        let Some(expected_provider) = admitted_provider else {
            assert!(row["route"].is_null());
            assert!(
                row["route_error"]
                    .as_str()
                    .unwrap()
                    .contains("MissingRoute")
            );
            let error = tool.execute(request, &context).await.unwrap_err();
            assert!(error.to_string().contains("MissingRoute"), "{error}");
            assert!(manager.read().await.agents.is_empty());
            assert!(manager.read().await.worker_records.is_empty());
            assert_eq!(calls.load(Ordering::SeqCst), 0);
            assert!(bodies.lock().unwrap().is_empty());
            drop(held_permit);
            continue;
        };
        assert_eq!(row["route"]["provider"], expected_provider, "{name}");
        assert_eq!(row["route"]["model"], pin_model, "{name}");
        assert_eq!(row["route"]["source"], "role.pin", "{name}");
        if pin_provider.is_some() {
            for extra in [
                json!({"model":"OtherRoute/fixture-review-model"}),
                json!({"model_strength":"faster"}),
            ] {
                let mut conflicting = request.clone();
                conflicting
                    .as_object_mut()
                    .unwrap()
                    .extend(extra.as_object().unwrap().clone());
                let error = tool.execute(conflicting, &context).await.unwrap_err();
                assert!(error.to_string().contains("pins"), "{error}");
                assert!(manager.read().await.agents.is_empty());
                assert!(manager.read().await.worker_records.is_empty());
                assert_eq!(calls.load(Ordering::SeqCst), 0);
            }
        }
        let mut matching = request.clone();
        matching["model"] = json!(format!("{expected_provider}/{pin_model}"));
        for request in [request, matching] {
            let started = tool.execute(request, &context).await.unwrap();
            let id = assert_admitted_route(
                &manager,
                &started,
                json!({
                    "requested_type":"reviewer", "canonical_role":"reviewer",
                    "requested_profile":null, "resolved_profile_id":null, "profile_origin":null,
                    "provider_id":expected_provider, "model_id":pin_model, "route_source":"role.pin"
                }),
            )
            .await;
            wait_for_queued_child(&mut mailbox_rx, &id).await;
            assert_eq!(calls.load(Ordering::SeqCst), 0);
            assert!(bodies.lock().unwrap().is_empty());
            let requested = manager.write().await.cancel_agent(&id).unwrap();
            let settled = settle_requested_child(&manager, requested).await;
            assert_eq!(
                settled.status,
                SubAgentStatus::Cancelled,
                "settled={settled:?}"
            );
            assert_eq!(
                manager.read().await.agents[&id].status,
                SubAgentStatus::Cancelled
            );
        }
        drop(held_permit);
    }
}

#[tokio::test]
async fn issue_6117_invalid_personal_profile_is_visible_and_never_admitted_as_builtin() {
    let _env = crate::test_support::lock_test_env();
    let root = tempdir().unwrap();
    let home = root.path().join("state");
    let _home = crate::test_support::EnvVarGuard::set("CODEWHALE_HOME", &home);
    std::fs::create_dir_all(home.join("agents")).unwrap();
    let profile = home.join("agents/scout.toml");
    std::fs::write(&profile, "provider = \"openrouter\"\nmodel = \"qwen/qwen3.7-plus\"\nallow_shell = false\ntrust = false\n").unwrap();
    let (client, calls, _, _) = delayed_chat_client(Duration::ZERO, "done").await;
    let config = <codewhale_runtime::config::Config as Default>::default()
        .with_legacy_root(Some("test-key".into()), Some(client.base_url().into()));
    let manager = new_shared_subagent_manager(root.path().to_path_buf(), 2);
    let context = ToolContext::new(root.path()).with_state_namespace("issue-6117");
    let runtime = SubAgentRuntime::new(
        client,
        "deepseek-v4-flash".into(),
        context.clone(),
        false,
        None,
        manager.clone(),
    )
    .with_api_config(config);
    let tool = AgentTool::new(manager.clone(), runtime);
    let discovered = tool
        .execute(json!({"action":"roster"}), &context)
        .await
        .unwrap();
    let roster: Value = serde_json::from_str(&discovered.content).unwrap();
    assert_eq!(roster["profile_load_issue_count"], 1);
    assert_eq!(roster["profile_load_issues"][0]["id"], "scout");
    for selector in ["scout", "explore", "member:SCOUT"] {
        let error = tool
            .execute(
                json!({"action":"start", "profile":selector, "prompt":"Inspect."}),
                &context,
            )
            .await
            .unwrap_err();
        assert!(error.to_string().contains("scout.toml"), "{error}");
    }
    assert_eq!(calls.load(Ordering::SeqCst), 0);
    assert!(manager.read().await.agents.is_empty());
    std::fs::write(&profile, "base_role = \"explore\"\nprovider = \"deepseek\"\nmodel = \"deepseek-v4-pro\"\nreasoning_effort = \"low\"\n[permissions]\nallow_shell = false\ntrust = false\n").unwrap();
    let started = tool
        .execute(
            json!({"action":"start", "profile":"scout", "prompt":"Say done."}),
            &context,
        )
        .await
        .unwrap();
    let meta = started.metadata.as_ref().unwrap();
    let receipt = &meta["child_route"];
    assert_eq!(receipt["resolved_profile_id"], "scout");
    assert_eq!(receipt["profile_origin"], "personal");
    assert_eq!(receipt["provider_id"], "deepseek");
    assert_eq!(receipt["model_id"], "deepseek-v4-pro");
    assert_eq!(receipt["effective_reasoning"], "low");
    assert_eq!(receipt["route_source"], "agent_profile.model");
    let id = meta["agent_id"].as_str().unwrap();
    let mut guard = manager.write().await;
    assert!(
        !guard.worker_records[id]
            .spec
            .runtime_profile
            .permissions
            .write
    );
    if guard.agents[id].status == SubAgentStatus::Running {
        guard.cancel_agent(id).unwrap();
    }
}

#[test]
fn stale_snapshot_publish_keeps_a_worker_registered_after_it_was_built() {
    let tmp = tempdir().unwrap();
    let state_path = tmp.path().join("subagents.v1.json");
    let mut manager = SubAgentManager::new(tmp.path().to_path_buf(), 4).with_state_path(state_path);
    manager
        .with_store_transaction(|manager| {
            manager.register_worker_for_session(
                make_worker_spec("worker_settled", tmp.path().to_path_buf()),
                "session-stale-snapshot",
                None,
            );
            manager.persist_state_synchronously()
        })
        .unwrap();
    let (_, stale) = manager.build_persist_payload().unwrap().unwrap();
    let mut spec = make_worker_spec("worker_fresh", tmp.path().to_path_buf());
    spec.child_route = Some(ChildRouteReceipt {
        requested_type: "explore".into(),
        requested_profile: None,
        resolved_profile_id: None,
        profile_origin: None,
        canonical_role: "explore".into(),
        provider_id: "deepseek".into(),
        model_id: "deepseek-v4-flash".into(),
        route_source: "role.pin".into(),
        fallback_note: None,
        requested_reasoning: "inherit".into(),
        effective_reasoning: None,
        runtime_version: "fixture".into(),
        runtime_build_sha: "fixture".into(),
    });
    manager.register_worker_for_session(spec, "session-stale-snapshot", None);
    assert!(
        !stale
            .workers
            .iter()
            .any(|record| record.spec.worker_id == "worker_fresh")
    );
    manager
        .store_authority
        .as_ref()
        .unwrap()
        .publish(&stale, None, None)
        .unwrap();
    assert!(manager.owns_store_record("worker_fresh"));
    manager.with_store_transaction(|_| Ok(())).unwrap();
    let fresh = manager
        .worker_records
        .get("worker_fresh")
        .expect("a stale snapshot must not evict a worker registered after it was built");
    assert_eq!(
        fresh
            .spec
            .child_route
            .as_ref()
            .map(|route| route.model_id.as_str()),
        Some("deepseek-v4-flash")
    );
}

#[tokio::test]
async fn profile_restrictions_bind_the_started_child() {
    let _env = crate::test_support::lock_test_env();
    let root = tempdir().unwrap();
    let home = root.path().join("state");
    let _home = crate::test_support::EnvVarGuard::set("CODEWHALE_HOME", &home);
    std::fs::create_dir_all(home.join("agents")).unwrap();
    for (name, role, body) in [
        ("plain", "worker", ""),
        ("quiet", "worker", "[permissions]\nallow_shell = false\n"),
        ("reader", "worker", "[tools]\nposture = \"read-only\"\n"),
        ("maker", "builder", "[tools]\nposture = \"read-only\"\n"),
        (
            "sealed",
            "verifier",
            "[tools]\nposture = \"read-only\"\n[permissions]\nallow_shell = false\n",
        ),
    ] {
        std::fs::write(
            home.join(format!("agents/{name}.toml")),
            format!("base_role = \"{role}\"\nmodel = \"deepseek-v4-flash\"\n{body}"),
        )
        .unwrap();
    }
    let (client, _, _, _) = delayed_chat_client(Duration::ZERO, "done").await;
    let config = <codewhale_runtime::config::Config as Default>::default()
        .with_legacy_root(Some("test-key".into()), Some(client.base_url().into()));
    let manager = new_shared_subagent_manager(root.path().to_path_buf(), 8);
    let context = ToolContext::new(root.path()).with_state_namespace("profile-limits");
    let runtime = SubAgentRuntime::new(
        client,
        "deepseek-v4-flash".into(),
        context.clone(),
        true,
        None,
        manager.clone(),
    )
    .with_api_config(config);
    let tool = AgentTool::new(manager.clone(), runtime);
    for (profile, write, shell) in [
        ("plain", true, ShellPolicy::Full),
        ("quiet", true, ShellPolicy::None),
        ("reader", false, ShellPolicy::ReadOnly),
        ("maker", false, ShellPolicy::ReadOnly),
        ("sealed", false, ShellPolicy::None),
    ] {
        let mut input = json!({"action":"start", "profile":profile, "prompt":"Look around."});
        if write {
            input["write_roots"] = json!([profile]);
        }
        let started = tool.execute(input, &context).await.unwrap();
        let id = started.metadata.as_ref().unwrap()["agent_id"]
            .as_str()
            .unwrap()
            .to_string();
        let mut guard = manager.write().await;
        let actual = &guard.worker_records[&id].spec.runtime_profile;
        assert_eq!(actual.permissions.write, write, "{profile}");
        assert_eq!(actual.shell, shell, "{profile}");
        if guard.agents[&id].status == SubAgentStatus::Running {
            guard.cancel_agent(&id).unwrap();
        }
    }
    for extra in [
        json!({"write_authority":"workspace_write"}),
        json!({"write_roots":["src"]}),
    ] {
        let mut input = json!({"action":"start", "profile":"reader", "prompt":"Edit it."});
        input
            .as_object_mut()
            .unwrap()
            .extend(extra.as_object().unwrap().clone());
        let error = tool.execute(input, &context).await.unwrap_err();
        assert!(error.to_string().contains("read"), "{error}");
    }
}

#[tokio::test]
async fn agent_text_states_the_provider_rule_the_spawn_enforces() {
    let _env = crate::test_support::lock_test_env();
    let home = tempdir().unwrap();
    let _home = crate::test_support::EnvVarGuard::set("CODEWHALE_HOME", home.path());
    let _openrouter_key = crate::test_support::EnvVarGuard::remove("OPENROUTER_API_KEY");
    let root = tempdir().unwrap();
    let (client, calls, _, _) = delayed_chat_client(Duration::ZERO, "done").await;
    let config = codewhale_runtime::config::Config::default()
        .with_legacy_root(Some("test-key".into()), Some(client.base_url().into()));
    let manager = new_shared_subagent_manager(root.path().to_path_buf(), 8);
    let context = ToolContext::new(root.path()).with_state_namespace("provider-rule-consumer");
    let runtime = SubAgentRuntime::new(
        client,
        "deepseek-v4-pro".into(),
        context.clone(),
        false,
        None,
        manager.clone(),
    )
    .with_api_config(config);
    let tool = AgentTool::new(manager.clone(), runtime);
    let roster = tool
        .execute(json!({"action": "roster"}), &context)
        .await
        .unwrap();
    let roster: Value = serde_json::from_str(&roster.content).unwrap();
    let help = roster["model_help"].as_str().unwrap();
    for part in ["exact provider/model", "credential present", "paid work"] {
        assert!(help.contains(part), "missing {part}: {help}");
    }

    let error = tool
        .execute(
            json!({"action": "start", "prompt": "Read one file.", "type": "explore",
                "model": "openrouter/tencent/hy4.1-flash"}),
            &context,
        )
        .await
        .unwrap_err()
        .to_string();
    for part in [
        "openrouter",
        "has no credential",
        "codewhale auth set --provider openrouter",
        "codewhale_info action=providers",
        "paid work",
    ] {
        assert!(error.contains(part), "missing {part}: {error}");
    }

    let error = tool
        .execute(
            json!({"action": "start", "prompt": "Read one file.", "type": "implement",
                "profile": "explore"}),
            &context,
        )
        .await
        .unwrap_err()
        .to_string();
    assert!(
        error.contains("Omit type when you pass profile."),
        "{error}"
    );
    assert_eq!(calls.load(Ordering::SeqCst), 0);
    drop(tool);

    let (client, calls, bodies, _) = delayed_chat_client(Duration::ZERO, "done").await;
    let mut config = codewhale_runtime::config::Config::default()
        .with_legacy_root(Some("test-key".into()), Some(client.base_url().into()));
    let router = config
        .provider_config_for_mut(&config.test_identity_for_kind(ProviderKind::Openrouter))
        .unwrap();
    router.api_key = Some("router-fixture-key".into());
    router.base_url = Some(client.base_url().into());
    let runtime = SubAgentRuntime::new(
        client,
        "deepseek-v4-pro".into(),
        context.clone(),
        false,
        None,
        manager.clone(),
    )
    .with_api_config(config);
    let tool = AgentTool::new(manager.clone(), runtime);
    let started = tool
        .execute(
            json!({"action": "start", "prompt": "Say done.", "type": "explore",
                "model": "openrouter/qwen/qwen3.7-plus"}),
            &context,
        )
        .await
        .unwrap();
    let meta = started.metadata.as_ref().unwrap();
    assert_eq!(meta["child_route"]["provider_id"], "openrouter");
    assert_eq!(meta["child_route"]["model_id"], "qwen/qwen3.7-plus");
    tokio::time::timeout(Duration::from_secs(5), async {
        while calls.load(Ordering::SeqCst) == 0 {
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await
    .expect("credentialed other provider receives the child request");
    assert_eq!(bodies.lock().unwrap()[0]["model"], "qwen/qwen3.7-plus");
    let id = meta["agent_id"].as_str().unwrap();
    let mut guard = manager.write().await;
    if guard.agents[id].status == SubAgentStatus::Running {
        guard.cancel_agent(id).unwrap();
    }
}

#[tokio::test]
async fn roster_matches_resolved_role_routes_across_fleet_role_all_without_side_effects() {
    use crate::fleet::store::{FleetFile, FleetScope, save_fleet, set_selected};
    let _env = crate::test_support::lock_test_env();
    let root = tempdir().unwrap();
    let _home = crate::test_support::EnvVarGuard::set("CODEWHALE_HOME", root.path().join("state"));
    let (client, calls, _, _) = delayed_chat_client(Duration::ZERO, "done").await;
    let mut config = <codewhale_runtime::config::Config as Default>::default()
        .with_legacy_root(Some("test-key".into()), Some(client.base_url().into()));
    config.subagents = Some(codewhale_runtime::config::SubagentsConfig {
        roles: Some(std::collections::HashMap::from([(
            "reviewer".to_string(),
            codewhale_runtime::config::SubagentRoleConfig {
                model: "deepseek-v4-pro".to_string(),
                replacements: Vec::new(),
            },
        )])),
        ..Default::default()
    });
    let mut fleet = FleetFile::new("Role guard".into(), None).unwrap();
    fleet.members.push(serde_json::from_value(json!({
        "id":"saved-review", "role":"reviewer", "provider":"deepseek", "model":"deepseek-v4-flash"
    })).unwrap());
    let path = save_fleet(&fleet, FleetScope::Workspace, root.path()).unwrap();
    crate::test_support::trust_workspace(root.path());
    set_selected(&fleet.name, FleetScope::Workspace, root.path()).unwrap();
    let before = std::fs::read_to_string(&path).unwrap();
    let manager = new_shared_subagent_manager(root.path().to_path_buf(), 8);
    let context = ToolContext::new(root.path()).with_state_namespace("all-roles-guard");
    let runtime = SubAgentRuntime::new(
        client,
        "deepseek-v4-flash".into(),
        context.clone(),
        false,
        None,
        manager.clone(),
    )
    .with_api_config(config);
    let tool = AgentTool::new(manager.clone(), runtime);
    let query = tool
        .execute(json!({"action":"roster"}), &context)
        .await
        .unwrap();
    let roster: Value = serde_json::from_str(&query.content).unwrap();
    assert_eq!(calls.load(Ordering::SeqCst), 0, "roster must not infer");
    assert_eq!(std::fs::read_to_string(&path).unwrap(), before);
    assert!(manager.read().await.agents.is_empty());
    let rows = roster["members"].as_array().unwrap();
    let roles = FleetRole::all();
    assert_eq!(rows.len(), roles.len());
    for (row, role) in rows.iter().zip(roles.iter()) {
        assert_eq!(row["role"], role.as_str());
        assert_eq!(row["route"]["provider"], "deepseek", "{role:?}");
        let mut request = json!({"action":"start", "type":role.as_str(), "prompt":"Say done."});
        if *role == FleetRole::Custom {
            request["allowed_tools"] = json!(["Read"]);
        }
        let started = tool.execute(request, &context).await.unwrap();
        let receipt = &started.metadata.as_ref().unwrap()["child_route"];
        for (discovery, dispatch) in [
            ("provider", "provider_id"),
            ("model", "model_id"),
            ("reasoning_effort", "effective_reasoning"),
            ("source", "route_source"),
        ] {
            assert_eq!(
                row["route"][discovery], receipt[dispatch],
                "{role:?}: {discovery}"
            );
        }
        let id = started.metadata.as_ref().unwrap()["agent_id"]
            .as_str()
            .unwrap();
        if manager.read().await.agents[id].status == SubAgentStatus::Running {
            manager.write().await.cancel_agent(id).unwrap();
        }
    }
    assert_eq!(std::fs::read_to_string(&path).unwrap(), before);
}

#[tokio::test]
async fn roster_selected_models_report_capability_and_configured_access_without_inference() {
    use crate::fleet::store::{FleetFile, FleetScope, save_fleet, set_selected};
    let _env = crate::test_support::lock_test_env();
    let root = tempdir().unwrap();
    let _home = crate::test_support::EnvVarGuard::set("CODEWHALE_HOME", root.path().join("state"));
    let (client, calls, _, _) = delayed_chat_client(Duration::ZERO, "done").await;
    let mut config = toml::from_str::<codewhale_runtime::config::Config>(
        r#"
[[custom_models]]
provider = "textonly"
base_url = "http://127.0.0.1:18002/v1"
id = "shared"
type = "chat"
tool_call = false
modalities = { input = ["text"], output = ["text"] }
[[custom_models]]
provider = "visualtools"
base_url = "http://127.0.0.1:18003/v1"
id = "shared"
type = "chat"
tool_call = true
modalities = { input = ["text", "image"], output = ["text"] }
[providers.textonly]
kind = "openai-compatible"
base_url = "http://127.0.0.1:18002/v1"
auth_mode = "none"
model = "shared"
[providers.visualtools]
kind = "openai-compatible"
base_url = "http://127.0.0.1:18003/v1"
auth_mode = "none"
model = "shared"
"#,
    )
    .unwrap()
    .with_legacy_root(Some("test-key".into()), Some(client.base_url().into()));
    let local_route = config
        .providers
        .get_or_insert_with(Default::default)
        .custom
        .entry("LocalRoute".to_string())
        .or_default();
    local_route.kind = Some("openai-compatible".to_string());
    local_route.api_key = Some("fixture-local-key".to_string());
    local_route.base_url = Some(client.base_url().into());
    local_route.model = Some("unlisted-fixture-model".to_string());
    let mut fleet = FleetFile::new("Capability display".into(), None).unwrap();
    fleet.members.push(
        serde_json::from_value(json!({
            "id":"unknown", "role":"", "shortlist":true,
            "provider":"LocalRoute", "model":"unlisted-fixture-model"
        }))
        .unwrap(),
    );
    fleet.members.push(
        serde_json::from_value(json!({
            "id":"visual", "role":"reviewer",
            "provider":"deepseek", "model":"deepseek-v4-flash", "requires":["vision"]
        }))
        .unwrap(),
    );
    save_fleet(&fleet, FleetScope::Workspace, root.path()).unwrap();
    crate::test_support::trust_workspace(root.path());
    set_selected(&fleet.name, FleetScope::Workspace, root.path()).unwrap();
    let manager = new_shared_subagent_manager(root.path().to_path_buf(), 2);
    let context = ToolContext::new(root.path()).with_state_namespace("capability-display");
    let runtime = SubAgentRuntime::new(
        client,
        "deepseek-v4-flash".into(),
        context.clone(),
        false,
        None,
        manager.clone(),
    )
    .with_api_config(config);
    let tool = AgentTool::new(manager.clone(), runtime);
    let query = tool
        .execute(json!({"action":"roster"}), &context)
        .await
        .unwrap();
    let roster: Value = serde_json::from_str(&query.content).unwrap();
    assert_eq!(calls.load(Ordering::SeqCst), 0, "discovery must not infer");
    assert_eq!(roster["model_total_count"], 2);
    let models = roster["models"].as_array().unwrap();
    assert_eq!(
        models[0]["selector"]["model"],
        "LocalRoute/unlisted-fixture-model"
    );
    assert!(models[0]["route"]["capability_badges"].is_null());
    assert_eq!(models[0]["route"]["native_tool_calls"], "unknown");
    assert_eq!(models[0]["route"]["image_input"], "unknown");
    assert_eq!(models[1]["route"]["native_tool_calls"], "supported");
    assert!(roster["next_offset"].is_null());
    assert_eq!(roster["truncated"], false);
    for (offset, model) in models.iter().enumerate() {
        let page = tool
            .execute(
                json!({"action":"roster","offset":offset,"limit":1}),
                &context,
            )
            .await
            .unwrap();
        let row: Value = serde_json::from_str(&page.content).unwrap();
        assert_eq!(row["models"][0]["selector"], model["selector"]);
        assert_eq!(row["model_count"], 1);
        assert_eq!(row["model_total_count"], 2);
        assert_eq!(row["model_has_more"], offset == 0);
        assert_eq!(row["next_offset"], json!((offset == 0).then_some(1)));
    }
    for input in [
        json!({"action":"roster","limit":0}),
        json!({"action":"roster","limit":21}),
        json!({"action":"roster","offset":-1}),
    ] {
        assert!(tool.execute(input, &context).await.is_err());
    }
    assert_eq!(models[0]["route"]["verified_access"], false);
    assert!(
        models[0]["route"]["reachability_note"]
            .as_str()
            .unwrap()
            .contains("not probed during roster discovery")
    );
    assert_eq!(models[1]["selector"]["model"], "deepseek/deepseek-v4-flash");
    assert!(models[1]["route"]["capability_badges"].is_array());
    assert!(models[1]["route"]["capability_source"].is_string());
    assert_eq!(models[1]["route"]["reachability"], "configured");
    let error = tool
        .execute(json!({"profile":"visual", "prompt":"Inspect."}), &context)
        .await
        .unwrap_err();
    assert!(error.to_string().contains("requires vision"), "{error}");
    assert_eq!(calls.load(Ordering::SeqCst), 0);

    for index in 2..65 {
        fleet.members.push(
            serde_json::from_value(json!({
                "id":format!("member-{index}"), "role":"", "shortlist":true,
                "provider":"LocalRoute", "model":format!("local-{index}")
            }))
            .unwrap(),
        );
    }
    save_fleet(&fleet, FleetScope::Workspace, root.path()).unwrap();
    let last = tool
        .execute(
            json!({"action":"roster","offset":64,"limit":null}),
            &context,
        )
        .await
        .unwrap();
    let last: Value = serde_json::from_str(&last.content).unwrap();
    assert_eq!(last["model_total_count"], 65);
    assert_eq!(
        last["models"][0]["selector"]["model"],
        "LocalRoute/local-64"
    );
    assert_eq!(last["truncated"], false);
    assert!(last["next_offset"].is_null());
    assert_eq!(calls.load(Ordering::SeqCst), 0);
    fleet.members.clear();
    for provider in ["textonly", "visualtools"] {
        fleet.members.push(
            serde_json::from_value(json!({
                "id":provider, "role":"", "shortlist":true,
                "provider":provider, "model":"shared"
            }))
            .unwrap(),
        );
    }
    save_fleet(&fleet, FleetScope::Workspace, root.path()).unwrap();
    let shared = tool
        .execute(json!({"action":"roster"}), &context)
        .await
        .unwrap();
    let shared: Value = serde_json::from_str(&shared.content).unwrap();
    let rows = &shared["models"];
    for field in ["native_tool_calls", "image_input"] {
        assert_eq!(rows[0]["route"][field], "unsupported", "{shared}");
        assert_eq!(rows[1]["route"][field], "supported", "{shared}");
    }
    assert_eq!(rows[0]["inventory_eligible"], false);
    assert_eq!(calls.load(Ordering::SeqCst), 0);
    fleet.members.clear();
    save_fleet(&fleet, FleetScope::Workspace, root.path()).unwrap();
    let empty = tool
        .execute(json!({"action":"roster"}), &context)
        .await
        .unwrap();
    let empty: Value = serde_json::from_str(&empty.content).unwrap();
    assert_eq!(empty["model_total_count"], 0);
    assert!(empty["models"].as_array().unwrap().is_empty());

    fleet.members.push(
        serde_json::from_value(json!({
            "id":"offline", "role":"", "shortlist":true,
            "provider":"deepseek", "model":"deepseek-v4-pro"
        }))
        .unwrap(),
    );
    save_fleet(&fleet, FleetScope::Workspace, root.path()).unwrap();
    let (offline_client, offline_calls, _, _) = delayed_chat_client(Duration::ZERO, "done").await;
    let offline_runtime = SubAgentRuntime::new(
        offline_client,
        "deepseek-v4-flash".into(),
        context.clone(),
        false,
        None,
        manager.clone(),
    );
    let offline_tool = AgentTool::new(manager.clone(), offline_runtime);
    let offline = offline_tool
        .execute(json!({"action":"roster"}), &context)
        .await
        .unwrap();
    let offline: Value = serde_json::from_str(&offline.content).unwrap();
    assert_eq!(offline_calls.load(Ordering::SeqCst), 0);
    assert_eq!(offline["model_total_count"], 1);
    assert_eq!(
        offline["models"][0]["route"]["reachability"],
        "configured_unprobed"
    );
    assert!(offline["models"][0]["route"]["readiness"].is_null());
    assert_eq!(offline["models"][0]["route"]["verified_access"], false);
    assert_eq!(
        offline["models"][0]["route"]["reachability_note"],
        "configured route from the selected Fleet; live access is not probed during roster discovery"
    );
}

#[tokio::test]
async fn task_provider_gateway_namespace_stays_on_session_provider_and_credentialed_switch_works() {
    let _env = crate::test_support::lock_test_env();
    let _live = crate::provider_lake::lock_live_snapshot();
    crate::provider_lake::clear_live_snapshot();
    let _openrouter_key = crate::test_support::EnvVarGuard::remove("OPENROUTER_API_KEY");
    let _openai_key = crate::test_support::EnvVarGuard::remove("OPENAI_API_KEY");
    let _deepseek_key = crate::test_support::EnvVarGuard::remove("DEEPSEEK_API_KEY");
    let root = tempdir().unwrap();
    let _home = crate::test_support::EnvVarGuard::set("CODEWHALE_HOME", root.path().join("state"));
    let manager = new_shared_subagent_manager(root.path().to_path_buf(), 4);
    let context = ToolContext::new(root.path()).with_state_namespace("task-provider-namespace");

    {
        let (client, _, _, _) = delayed_chat_client(Duration::ZERO, "done").await;
        let mut config = <codewhale_runtime::config::Config as Default>::default()
            .with_legacy_root(Some("test-key".into()), Some(client.base_url().into()));
        let router = config
            .provider_config_for_mut(&config.test_identity_for_kind(ProviderKind::Openrouter))
            .unwrap();
        router.api_key = Some("test-router-key".into());
        router.base_url = Some(client.base_url().into());
        let runtime = SubAgentRuntime::new(
            client,
            "deepseek-v4-flash".into(),
            context.clone(),
            false,
            None,
            manager.clone(),
        )
        .with_api_config(config);
        let tool = AgentTool::new(manager.clone(), runtime);
        let started = tool
            .execute(
                json!({"action":"start", "type":"explore", "prompt":"Say done.",
                    "model":"openrouter/qwen/qwen3.7-plus"}),
                &context,
            )
            .await
            .unwrap();
        let meta = started.metadata.as_ref().unwrap();
        assert_eq!(meta["child_route"]["provider_id"], "openrouter");
        assert_eq!(meta["child_route"]["model_id"], "qwen/qwen3.7-plus");
        assert_eq!(meta["child_route"]["route_source"], "task.model");
        manager
            .write()
            .await
            .cancel_agent(meta["agent_id"].as_str().unwrap())
            .unwrap();
    }

    for deepseek_credential in [true, false] {
        let (client, _, _, _) = delayed_chat_client(Duration::ZERO, "done").await;
        let base_url = client.base_url().to_string();
        let mut config = if deepseek_credential {
            <codewhale_runtime::config::Config as Default>::default()
                .with_legacy_root(Some("test-key".into()), Some(base_url.clone()))
        } else {
            <codewhale_runtime::config::Config as Default>::default()
        };
        let router_identity = config.test_identity_for_kind(ProviderKind::Openrouter);
        let router = config.provider_config_for_mut(&router_identity).unwrap();
        router.api_key = Some("test-router-key".into());
        router.base_url = Some(base_url);
        config.scope_to_provider_identity(&router_identity).unwrap();
        let client = CodewhaleClient::new(&config).unwrap();
        let runtime = SubAgentRuntime::new(
            client,
            "qwen/qwen3.7-plus".into(),
            context.clone(),
            false,
            None,
            manager.clone(),
        )
        .with_api_config(config);
        let tool = AgentTool::new(manager.clone(), runtime);
        let started = tool
            .execute(
                json!({"action":"start", "type":"explore", "prompt":"Say done.",
                    "model":"deepseek/deepseek-v4-flash"}),
                &context,
            )
            .await
            .unwrap();
        let meta = started.metadata.as_ref().unwrap();
        assert_eq!(
            meta["child_route"]["provider_id"], "openrouter",
            "deepseek_credential={deepseek_credential}"
        );
        assert_eq!(
            meta["child_route"]["model_id"], "deepseek/deepseek-v4-flash",
            "deepseek_credential={deepseek_credential}"
        );
        assert_eq!(meta["child_route"]["route_source"], "task.model");
        manager
            .write()
            .await
            .cancel_agent(meta["agent_id"].as_str().unwrap())
            .unwrap();
    }

    {
        let (client, _, _, _) = delayed_chat_client(Duration::ZERO, "done").await;
        let base_url = client.base_url().to_string();
        let mut config = <codewhale_runtime::config::Config as Default>::default();
        let local = config
            .providers
            .get_or_insert_with(Default::default)
            .custom
            .entry("LocalRoute".to_string())
            .or_default();
        local.kind = Some("openai-compatible".to_string());
        local.api_key = Some("fixture-local-key".to_string());
        local.base_url = Some(base_url);
        local.model = Some("openai/fixture-model".to_string());
        config.provider = Some("LocalRoute".to_string());
        let identity = config.resolve_provider_pin_identity("LocalRoute").unwrap();
        config.scope_to_provider_identity(&identity).unwrap();
        let client = CodewhaleClient::new(&config).unwrap();
        let runtime = SubAgentRuntime::new(
            client,
            "openai/fixture-model".into(),
            context.clone(),
            false,
            None,
            manager.clone(),
        )
        .with_api_config(config);
        let tool = AgentTool::new(manager.clone(), runtime);
        let started = tool
            .execute(
                json!({"action":"start", "type":"explore", "prompt":"Say done.",
                    "model":"openai/fixture-model"}),
                &context,
            )
            .await
            .unwrap();
        let meta = started.metadata.as_ref().unwrap();
        assert_eq!(meta["child_route"]["provider_id"], "LocalRoute");
        assert_eq!(meta["child_route"]["model_id"], "openai/fixture-model");
        assert_eq!(meta["child_route"]["route_source"], "task.model");
        manager
            .write()
            .await
            .cancel_agent(meta["agent_id"].as_str().unwrap())
            .unwrap();
    }
}

#[tokio::test]
#[allow(
    clippy::print_stdout,
    reason = "Isolated benchmark output with --nocapture"
)]
async fn roster_refresh_measurement() {
    let repo = init_subagent_git_repo();
    let worktrees = tempdir().unwrap();
    for separate in [false, true] {
        let mut manager = SubAgentManager::new(repo.path().to_path_buf(), 8);
        let boot = manager.session_boot_id().to_string();
        for i in 0..8 {
            let id = format!("child-{i}");
            insert_prior_session_agent(&mut manager, &id, SubAgentStatus::Running, &boot);
            let agent = manager.agents.get_mut(&id).unwrap();
            agent.owner_session_id = "roster-measurement".to_string();
            if separate {
                let path = worktrees.path().join(&id);
                git(
                    repo.path(),
                    &["worktree", "add", "-b", &id, path.to_str().unwrap()],
                );
                agent.workspace = path;
            }
            agent.checkpoint = Some(make_checkpoint(
                &id,
                8,
                (0..8)
                    .map(|_| text_message("assistant", &"x".repeat(30_000)))
                    .collect(),
            ));
        }
        for projected in [false, true] {
            TEST_GIT_BRANCH_READS.with(|reads| reads.set(0));
            let mut elapsed = Vec::new();
            let mut bytes = 0;
            for _ in 0..100 {
                let start = Instant::now();
                let agents = if projected {
                    manager.list_for_session("roster-measurement")
                } else {
                    manager
                        .agents
                        .values()
                        .filter(|agent| {
                            manager.agent_is_owned_by_session(agent, "roster-measurement")
                        })
                        .map(|agent| manager.snapshot_for_listing(agent))
                        .collect()
                };
                elapsed.push(start.elapsed().as_micros());
                bytes += agents
                    .iter()
                    .filter_map(|agent| agent.checkpoint.as_ref())
                    .flat_map(|checkpoint| &checkpoint.messages)
                    .map(|message| message_text(message).len())
                    .sum::<usize>();
                assert_eq!(agents.len(), 8);
            }
            let branch_reads = TEST_GIT_BRANCH_READS.with(|reads| reads.get());
            assert_eq!(branch_reads, if projected && !separate { 100 } else { 800 });
            assert_eq!(bytes, if projected { 0 } else { 192_000_000 });
            elapsed.sort_unstable();
            println!(
                "separate={separate} projected={projected} refreshes=100 branch_reads={branch_reads} transcript_bytes={bytes} median_us={} p95_us={}",
                elapsed[50], elapsed[95]
            );
        }

        let assert_projection = |listed: &[SubAgentResult], manager: &SubAgentManager| {
            for entry in listed {
                let full = manager.get_result(&entry.agent_id).unwrap();
                let mut expected = serde_json::to_value(&full).unwrap();
                let mut actual = serde_json::to_value(entry).unwrap();
                expected.as_object_mut().unwrap().remove("duration_ms");
                actual.as_object_mut().unwrap().remove("duration_ms");
                if let Some(checkpoint) = expected.get_mut("checkpoint") {
                    checkpoint.as_object_mut().unwrap().remove("messages");
                    checkpoint["omitted_messages"] = checkpoint["message_count"].clone();
                }
                assert_eq!(actual, expected);
                assert_eq!(entry.started_at, full.started_at);
                assert_eq!(entry.heartbeat_timeout_ms, full.heartbeat_timeout_ms);
            }
        };
        let checkpoint = manager
            .agents
            .get_mut("child-0")
            .unwrap()
            .checkpoint
            .as_mut()
            .unwrap();
        checkpoint.message_count += 2;
        checkpoint.omitted_messages = 2;
        let Event::AgentList { agents, .. } = manager.agent_list_event("roster-measurement") else {
            panic!("expected roster");
        };
        assert_projection(&agents, &manager);
        let changed_workspace = manager.agents["child-0"].workspace.clone();
        git(
            &changed_workspace,
            &[
                "checkout",
                "-b",
                if separate {
                    "changed-separate"
                } else {
                    "changed-shared"
                },
            ],
        );
        let listed = manager.list_filtered_for_session("roster-measurement", false);
        assert_eq!(listed.len(), 8);
        assert_projection(&listed, &manager);

        let archived = manager.agents.get_mut("child-7").unwrap();
        archived.status = SubAgentStatus::Completed;
        archived.session_boot_id = "old-boot".to_string();
        let foreign = manager.agents.get_mut("child-6").unwrap();
        foreign.owner_session_id = "other-session".to_string();
        let default = manager.list_filtered_for_session("roster-measurement", false);
        assert_eq!(default.len(), 6);
        assert!(
            default
                .iter()
                .all(|entry| entry.agent_id != "child-6" && entry.agent_id != "child-7")
        );
        assert_projection(&default, &manager);
        let archived = manager.list_filtered_for_session("roster-measurement", true);
        assert_eq!(archived.len(), 7);
        assert!(
            archived
                .iter()
                .any(|entry| entry.agent_id == "child-7" && entry.from_prior_session)
        );
        assert!(archived.iter().all(|entry| entry.agent_id != "child-6"));
        assert_projection(&archived, &manager);
        let other = manager.list_filtered_for_session("other-session", true);
        assert_eq!(other.len(), 1);
        assert_eq!(other[0].agent_id, "child-6");
        assert_projection(&other, &manager);

        let cancelled_before = manager.get_result("child-0").unwrap();
        let cancelled = manager
            .cancel_agent_for_session("roster-measurement", "child-0")
            .unwrap();
        assert_eq!(cancelled.status, SubAgentStatus::Cancelled);
        assert_eq!(cancelled.checkpoint, cancelled_before.checkpoint);
        let mut completed = manager.get_result("child-1").unwrap();
        completed.status = SubAgentStatus::Completed;
        completed.result = Some("finished".to_string());
        let completed_checkpoint = completed.checkpoint.clone();
        assert!(
            manager
                .finish_terminal_result("child-1", completed, false, false)
                .unwrap()
        );
        let completed = manager.get_result("child-1").unwrap();
        assert_eq!(completed.status, SubAgentStatus::Completed);
        assert_eq!(completed.result.as_deref(), Some("finished"));
        assert_eq!(completed.checkpoint, completed_checkpoint);
        let listed = manager.list_filtered_for_session("roster-measurement", false);
        assert_projection(&listed, &manager);
    }
}
