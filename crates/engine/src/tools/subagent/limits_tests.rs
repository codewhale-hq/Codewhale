use super::tests::{make_snapshot, make_worker_spec, stub_runtime};
use super::*;
use tempfile::tempdir;

#[test]
fn depth_one_child_cannot_spawn_a_grandchild_even_with_a_wider_profile() {
    let root = stub_runtime().with_max_spawn_depth(1);
    let mut child = root.child_runtime();
    child.worker_profile = worker_profile_for_spawn(
        &child,
        &FleetRole::Worker,
        &AgentWorkerToolProfile::Inherited,
        "deepseek-v4-flash",
        None,
        false,
    );
    assert_eq!(child.spawn_depth, 1);
    assert_eq!(child.max_spawn_depth, 1);
    assert_eq!(child.worker_profile.max_spawn_depth, 1);
    assert_eq!(child.worker_profile.spawn_depth, 1);
    assert!(child.would_exceed_depth());
    assert!(!child.worker_profile.can_spawn_child());
    child.worker_profile.max_spawn_depth = u32::MAX;
    assert!(
        child.would_exceed_depth(),
        "a widened projection cannot bypass runtime ceiling"
    );
    assert!(child.background_runtime().would_exceed_depth());
}

#[test]
fn depth_overflow_fails_closed() {
    let mut runtime = stub_runtime();
    runtime.spawn_depth = u32::MAX;
    runtime.max_spawn_depth = u32::MAX;
    assert!(runtime.would_exceed_depth());
    assert_eq!(runtime.child_runtime().spawn_depth, u32::MAX);
}

#[test]
fn old_relative_profile_depth_does_not_gain_authority_on_recovery() {
    let tmp = tempdir().unwrap();
    let mut spec = make_worker_spec("legacy", tmp.path().to_path_buf());
    spec.spawn_depth = 2;
    spec.max_spawn_depth = 3;
    spec.runtime_profile.max_spawn_depth = 1; // old remaining allowance
    let record = AgentWorkerRecord::new(spec, epoch_millis_now());
    let mut encoded = serde_json::to_value(&record).unwrap();
    encoded["spec"]["runtime_profile"]
        .as_object_mut()
        .unwrap()
        .remove("spawn_depth");
    let decoded: AgentWorkerRecord = serde_json::from_value(encoded).unwrap();
    let recovered = normalize_worker_record(decoded);
    assert_eq!(recovered.spec.runtime_profile.spawn_depth, 2);
    assert_eq!(recovered.spec.max_spawn_depth, 1);
    assert_eq!(recovered.spec.runtime_profile.max_spawn_depth, 1);
    assert!(!recovered.spec.runtime_profile.can_spawn_child());
}

#[test]
fn operator_and_inherited_budgets_only_narrow_including_zero_sentinels() {
    assert_eq!(resolve_max_steps(FleetRole::Worker, Some(99), Some(7)), 7);
    assert_eq!(resolve_max_steps(FleetRole::Worker, Some(0), Some(7)), 7);
    let parent = WorkerRuntimeProfile {
        max_steps: 8,
        wall_time_secs: Some(40),
        wall_deadline_ms: Some(123_000),
        ..WorkerRuntimeProfile::default()
    };
    let requested = WorkerRuntimeProfile {
        wall_time_secs: Some(4_000),
        wall_deadline_ms: Some(456_000),
        ..WorkerRuntimeProfile::default()
    };
    let child = parent.derive_child(&requested);
    assert_eq!(child.max_steps, 8);
    assert_eq!(child.wall_time_secs, Some(40));
    assert_eq!(child.wall_deadline_ms, Some(123_000));
}

#[test]
fn child_runtime_budget_context_reports_every_resolved_limit() {
    let mut runtime = stub_runtime();
    runtime.worker_profile.wall_time_secs = Some(1_800);
    runtime.worker_profile.wall_deadline_ms = Some(epoch_millis_now() + 1_700_000);
    let context = child_runtime_budget_context(&runtime, 50);
    assert!(context.contains("Runtime limits:"));
    assert!(context.contains("wall clock: task work stops about"));
    assert!(context.contains("total run budget 30m 00s"));
    assert!(context.contains("50 model turns"));
    assert!(!context.contains("reserved"));
    assert!(context.contains("configured owner limits are enforced"));
    assert!(context.contains("There is no token budget and no per-step context cap"));
}

#[test]
fn child_runtime_budget_context_names_unbounded_limits_honestly() {
    let runtime = stub_runtime();
    let context = child_runtime_budget_context(&runtime, 0);
    assert!(context.contains("wall clock: no wall-clock limit."));
    assert!(context.contains("model steps: no per-run step cap."));
    assert!(context.contains("There is no token budget"));
    assert!(context.contains("Continue until the task is complete"));
    assert!(!context.contains("reserved hand-back turn"));
}

#[test]
fn child_runtime_budget_context_tells_the_child_it_compacts_like_the_parent() {
    let mut runtime = stub_runtime();
    let context = child_runtime_budget_context(&runtime, 0);
    assert!(
        !context.contains("no automatic compaction"),
        "children compact like the parent: {context}"
    );
    assert!(
        context.contains("compacts it automatically") && context.contains("the run continues"),
        "{context}"
    );
    assert!(
        !context.contains("input tokens"),
        "no per-step input cap: {context}"
    );

    // The parent's opt-out is the child's opt-out, and the prompt says so.
    runtime.compaction.enabled = false;
    let context = child_runtime_budget_context(&runtime, 0);
    assert!(
        context.contains("Automatic context compaction is disabled for this session"),
        "{context}"
    );
    assert!(!context.contains("compacts it automatically"), "{context}");
}

fn child_route_window(runtime: &SubAgentRuntime) -> u32 {
    let route = runtime
        .client
        .effective_route_envelope(&runtime.model, chrono::Utc::now());
    let limits = runtime
        .client
        .resolve_model_route(&runtime.model)
        .ok()
        .and_then(|candidate| crate::route_budget::known_route_limits(candidate.limits()))
        .or_else(|| runtime.client.route_limits());
    crate::route_budget::route_context_window_tokens(route.provider, &route.model, limits)
}

fn provider_runtime(provider: &str, model: &str, root: &std::path::Path) -> SubAgentRuntime {
    let mut runtime = super::tests::stub_runtime_for_provider(provider);
    runtime.model = model.to_string();
    runtime.context = ToolContext::new(root.to_path_buf());
    runtime
}

#[test]
fn child_compaction_config_recomputes_window_trigger_image_and_summary_route() {
    let tmp = tempdir().unwrap();
    let _live = crate::provider_lake::lock_live_snapshot();
    crate::provider_lake::clear_live_snapshot();
    let parent_large = provider_runtime("zai", "glm-5.2", tmp.path());
    let child_small = provider_runtime("ollama", "qwen3:8b", tmp.path());
    let large_window = child_route_window(&parent_large);
    let small_window = child_route_window(&child_small);
    assert!(
        large_window > small_window,
        "fixture needs a large parent route and a small child route: {large_window} vs {small_window}"
    );

    let route = child_small
        .client
        .effective_route_envelope(&child_small.model, chrono::Utc::now());
    let route_limits = child_small
        .client
        .resolve_model_route(&child_small.model)
        .ok()
        .and_then(|candidate| crate::route_budget::known_route_limits(candidate.limits()))
        .or_else(|| child_small.client.route_limits());
    let parent_threshold = (u64::from(large_window) * 85 / 100) as usize;
    let mut runtime = child_small.clone();
    runtime.compaction = crate::compaction::CompactionConfig {
        enabled: true,
        token_threshold: parent_threshold,
        effective_context_window: Some(large_window),
        summary_instructions: Some("keep file paths".to_string()),
        retained_user_message_tokens: 777,
        focus: Some("manual focus never leaks into auto passes".to_string()),
        runtime_cost_owner: Some("parent-lease".to_string()),
        ..crate::compaction::CompactionConfig::default()
    };
    let config = engine::bind_child_compaction_config(&runtime);
    assert!(config.enabled);
    assert_eq!(config.effective_context_window, Some(small_window));
    assert_eq!(config.model, child_small.model);
    assert_eq!(
        config.image_input,
        child_small
            .client
            .resolve_model_route(&child_small.model)
            .unwrap()
            .capabilities()
            .image_input
    );
    assert_eq!(
        config.token_threshold,
        crate::route_budget::compaction_threshold_for_route_at_percent_with_window(
            route.provider,
            &route.model,
            route_limits,
            Some(small_window),
            85.0,
        )
    );
    assert!(config.token_threshold < small_window as usize);
    assert_ne!(config.token_threshold, parent_threshold);
    assert_eq!(
        config.summary_instructions.as_deref(),
        Some("keep file paths")
    );
    assert_eq!(config.retained_user_message_tokens, 777);
    assert_eq!(config.focus, None);
    assert_eq!(config.runtime_cost_owner.as_deref(), Some("parent-lease"));
    assert_eq!(config.workspace, Some(runtime.context.workspace.clone()));

    let route = parent_large
        .client
        .effective_route_envelope(&parent_large.model, chrono::Utc::now());
    let route_limits = parent_large
        .client
        .resolve_model_route(&parent_large.model)
        .ok()
        .and_then(|candidate| crate::route_budget::known_route_limits(candidate.limits()))
        .or_else(|| parent_large.client.route_limits());
    let small_parent_threshold = (u64::from(small_window) * 80 / 100) as usize;
    let mut runtime = parent_large.clone();
    runtime.compaction = crate::compaction::CompactionConfig {
        enabled: true,
        token_threshold: small_parent_threshold,
        effective_context_window: Some(small_window),
        ..crate::compaction::CompactionConfig::default()
    };
    let config = engine::bind_child_compaction_config(&runtime);
    assert_eq!(config.effective_context_window, Some(large_window));
    assert_eq!(config.model, parent_large.model);
    assert_eq!(
        config.token_threshold,
        crate::route_budget::compaction_threshold_for_route_at_percent_with_window(
            route.provider,
            &route.model,
            route_limits,
            Some(large_window),
            small_parent_threshold as f64 * 100.0 / f64::from(small_window),
        )
    );
    assert!(config.token_threshold > small_parent_threshold);

    let mut runtime = stub_runtime();
    let window = child_route_window(&runtime);
    runtime.compaction = crate::compaction::CompactionConfig {
        enabled: false,
        token_threshold: 12_345,
        effective_context_window: Some(window),
        summary_instructions: Some("keep file paths".to_string()),
        retained_user_message_tokens: 777,
        focus: Some("manual focus never leaks into auto passes".to_string()),
        runtime_cost_owner: Some("parent-lease".to_string()),
        ..crate::compaction::CompactionConfig::default()
    };
    let config = engine::bind_child_compaction_config(&runtime);
    assert!(!config.enabled, "the parent's opt-out holds for children");
    assert_eq!(config.token_threshold, 12_345, "same window, same trigger");
    assert_eq!(config.effective_context_window, Some(window));
    assert_eq!(config.model, runtime.model);
    assert_eq!(config.focus, None);
    assert_eq!(
        config.summary_instructions.as_deref(),
        Some("keep file paths")
    );
    assert_eq!(config.retained_user_message_tokens, 777);
    assert_eq!(config.runtime_cost_owner.as_deref(), Some("parent-lease"));
    assert_eq!(config.workspace, Some(runtime.context.workspace.clone()));
}

#[test]
fn per_call_budget_fields_reject_empty_zero_null_negative_and_oversized_values() {
    for field in ["max_steps", "wall_time_secs"] {
        for invalid in [
            json!(0),
            json!(-1),
            json!(null),
            json!(""),
            json!("7"),
            json!(false),
            json!(1.5),
        ] {
            let mut input = json!({"prompt": "inspect"});
            input[field] = invalid;
            assert!(parse_spawn_request(&input).is_err(), "{input}");
        }
    }
    for (field, value) in [
        ("max_steps", u64::from(u32::MAX) + 1),
        ("wall_time_secs", u64::MAX / 1_000 + 1),
    ] {
        let mut input = json!({"prompt": "inspect"});
        input[field] = json!(value);
        assert!(parse_spawn_request(&input).is_err(), "{input}");
    }
}

#[test]
fn budget_partial_handback_is_bounded_and_keeps_unknown_usage_honest() {
    let mut snapshot = make_snapshot(SubAgentStatus::Running);
    snapshot.result = Some("partial 🐳 ".repeat(2_000));
    let execution_id = new_child_execution_id(&snapshot.agent_id);
    let messages: Vec<Message> = serde_json::from_value(json!([
        {"role":"assistant","content":[
            {"type":"tool_use","id":"read","execution_id":execution_id,"name":"read","input":{"path":"file.md"}}
        ]},
        {"role":"user","content":[
            {"type":"tool_result","tool_use_id":"read","execution_id":execution_id,"content":"WALL_RESULT_CANARY"}
        ]}
    ])).unwrap();
    snapshot.checkpoint = Some(build_subagent_checkpoint(
        &snapshot.agent_id,
        "pending",
        &messages,
        snapshot.steps_taken,
        true,
    ));
    let result = budget_partial_result(
        snapshot,
        Some(codewhale_protocol::agent_run::AgentLimitKind::WallTime),
        "child wall-time budget exhausted",
        None,
        str::to_owned,
    );
    assert_eq!(result.status, SubAgentStatus::BudgetExhausted);
    let summary = result.result.as_ref().unwrap();
    let digest = summary.split_once("Partial output:\n").unwrap().1;
    assert!(digest.chars().count() <= 4_000);
    assert!(digest.contains("Read file.md — result retained"));
    assert!(digest.contains("Worker report (unverified)"));
    assert!(!digest.contains("WALL_RESULT_CANARY"));
    assert!(summary.contains("usage has not been reported"));
    assert!(summary.contains("makes no further model request"));
    let checkpoint = result.checkpoint.as_ref().unwrap();
    assert!(!checkpoint.continuable);
    assert_eq!(
        subagent_failure_class(&result, &checkpoint.reason),
        "wall_time_budget"
    );
}

#[tokio::test]
async fn launch_narrows_all_limits_and_continuation_cannot_restart_deadline() {
    let tmp = tempdir().unwrap();
    let manager = Arc::new(RwLock::new(
        SubAgentManager::new(tmp.path().to_path_buf(), 4)
            .with_default_max_steps(Some(4))
            .with_default_wall_time(Some(Duration::from_secs(10))),
    ));
    let mut runtime = stub_runtime().child_runtime();
    runtime.context = ToolContext::new(tmp.path().to_path_buf());
    runtime.manager = Arc::clone(&manager);
    runtime.cancel_token.cancel(); // inspect admission; no provider request may run
    let options = SubAgentSpawnOptions {
        max_steps: Some(999),
        wall_time: Some(Duration::from_secs(999)),
        ..Default::default()
    };
    let mut guard = manager.write().await;
    let child = guard
        .spawn_background_with_assignment_options(
            Arc::clone(&manager),
            runtime.clone(),
            FleetRole::Scout,
            "inspect".to_string(),
            SubAgentAssignment::new("inspect".to_string(), None),
            Some(vec![]),
            options,
            None,
        )
        .unwrap();
    let profile = &guard.worker_records[&child.agent_id].spec.runtime_profile;
    assert_eq!(profile.max_steps, 4);
    assert!(profile.wall_time_secs.unwrap() <= 10);
    // Continuation admission requires the same actor to settle before its saved deadline is checked.
    let requested = guard.cancel_agent(&child.agent_id).unwrap();
    drop(guard);
    let settled = settle_requested_child(&manager, requested).await;
    assert_eq!(settled.status, SubAgentStatus::Cancelled);
    let mut guard = manager.write().await;
    guard
        .worker_records
        .get_mut(&child.agent_id)
        .unwrap()
        .spec
        .runtime_profile
        .wall_deadline_ms = Some(1);
    let refused = guard.spawn_background_with_assignment_options(
        Arc::clone(&manager),
        runtime,
        FleetRole::Scout,
        "continue".to_string(),
        SubAgentAssignment::new("continue".to_string(), None),
        Some(vec![]),
        SubAgentSpawnOptions {
            resume_from_agent_id: Some(child.agent_id),
            ..Default::default()
        },
        None,
    );
    assert!(
        refused
            .unwrap_err()
            .to_string()
            .contains("cannot reset its deadline")
    );
}

#[tokio::test]
async fn child_wall_time_is_unbounded_unless_an_owner_sets_it() {
    let tmp = tempdir().unwrap();
    let manager = Arc::new(RwLock::new(SubAgentManager::new(
        tmp.path().to_path_buf(),
        4,
    )));
    let mut runtime = stub_runtime().child_runtime();
    runtime.context = ToolContext::new(tmp.path().to_path_buf());
    runtime.manager = Arc::clone(&manager);
    runtime.worker_profile.wall_time_secs = None;
    runtime.cancel_token.cancel(); // inspect admission; no provider request may run
    let spawn = |guard: &mut SubAgentManager, wall_time: Option<Duration>| {
        let child = guard
            .spawn_background_with_assignment_options(
                Arc::clone(&manager),
                runtime.clone(),
                FleetRole::Scout,
                "inspect".to_string(),
                SubAgentAssignment::new("inspect".to_string(), None),
                Some(vec![]),
                SubAgentSpawnOptions {
                    wall_time,
                    ..Default::default()
                },
                None,
            )
            .unwrap();
        guard.worker_records[&child.agent_id]
            .spec
            .runtime_profile
            .clone()
    };
    let mut guard = manager.write().await;
    let unbounded = spawn(&mut guard, None);
    assert_eq!(unbounded.wall_time_secs, None);
    assert_eq!(unbounded.wall_deadline_ms, None);
    assert_eq!(
        spawn(&mut guard, Some(Duration::from_secs(48 * 60 * 60))).wall_time_secs,
        Some(48 * 60 * 60),
        "an owner-selected limit is not shortened by a built-in ceiling"
    );
    drop(guard);
    for owner_steps in [0, 7, 90] {
        runtime.worker_profile.max_steps = owner_steps;
        let args = json!({
            "action": "start",
            "type": "explore",
            "prompt": "inspect",
            "max_steps": 1,
            "wall_time_secs": 1,
            "max_output_tokens": 1,
            "max_depth": 0
        });
        let mut closed_before_commit = 0;
        let result = loop {
            match AgentTool::new(Arc::clone(&manager), runtime.clone())
                .execute(args.clone(), &runtime.context)
                .await
            {
                Ok(result) => break result,
                Err(error)
                    if closed_before_commit < 50
                        && error
                            .to_string()
                            .contains("prepared child execution owner closed") =>
                {
                    closed_before_commit += 1;
                }
                Err(error) => panic!("legacy model caps cannot restrict the child: {error}"),
            }
        };
        let receipt: Value = serde_json::from_str(&result.content).unwrap();
        assert_eq!(receipt["effective_limits"]["max_steps"], owner_steps);
        assert!(receipt["effective_limits"]["wall_deadline_ms"].is_null());
        assert_eq!(receipt["ignored_limit_fields"].as_array().unwrap().len(), 4);
        let guard = manager.read().await;
        let record = &guard.worker_records[receipt["agent_id"].as_str().unwrap()];
        assert_eq!(record.spec.max_spawn_depth, runtime.max_spawn_depth);
    }
}

#[tokio::test]
async fn resume_intersects_saved_write_shell_and_tool_permissions_with_current_caller() {
    let tmp = tempdir().unwrap();
    let manager = Arc::new(RwLock::new(SubAgentManager::new(
        tmp.path().to_path_buf(),
        4,
    )));
    let mut runtime = stub_runtime().child_runtime();
    runtime.context = ToolContext::new(tmp.path().to_path_buf());
    runtime.manager = Arc::clone(&manager);
    runtime.cancel_token.cancel();
    runtime.worker_profile.permissions.write = false;
    runtime.worker_profile.permissions.network = false;
    runtime.worker_profile.shell = ShellPolicy::ReadOnly;
    runtime.worker_profile.tools = ToolScope::Explicit(vec!["read_file".to_string()]);
    runtime.worker_profile.denied_tools = vec!["exec_shell".to_string()];
    let saved = WorkerRuntimeProfile::for_role(FleetRole::Worker);
    let mut guard = manager.write().await;
    let child = guard
        .spawn_background_with_assignment_options(
            Arc::clone(&manager),
            runtime,
            FleetRole::Worker,
            "resume".to_string(),
            SubAgentAssignment::new("resume".to_string(), None),
            None,
            SubAgentSpawnOptions {
                preserve_runtime_profile: Some(saved),
                ..Default::default()
            },
            None,
        )
        .unwrap();
    let profile = &guard.worker_records[&child.agent_id].spec.runtime_profile;
    assert!(!profile.permissions.write);
    assert!(!profile.permissions.network);
    assert_eq!(profile.shell, ShellPolicy::ReadOnly);
    assert_eq!(
        profile.tools,
        ToolScope::Explicit(vec!["read_file".to_string()])
    );
    assert!(profile.denied_tools.contains(&"exec_shell".to_string()));
}

#[tokio::test]
async fn root_fork_of_depth_two_leaf_cannot_regain_a_generation() {
    let tmp = tempdir().unwrap();
    let manager = Arc::new(RwLock::new(SubAgentManager::new(
        tmp.path().to_path_buf(),
        4,
    )));
    let mut runtime = stub_runtime().with_max_spawn_depth(3).child_runtime();
    runtime.context = ToolContext::new(tmp.path().to_path_buf());
    runtime.manager = Arc::clone(&manager);
    runtime.cancel_token.cancel();
    let mut guard = manager.write().await;
    let (canonical, directory) =
        codewhale_util::workspace_dir::open_workspace_directory(tmp.path()).unwrap();
    guard
        .admit_coordination_workspace(tmp.path().to_path_buf(), canonical, Arc::new(directory))
        .unwrap();
    let source_id = guard.insert_test_running_direct_child("leaf", tmp.path());
    guard.cancel_agent(&source_id).unwrap();
    let mut source = make_worker_spec(&source_id, tmp.path().to_path_buf());
    source.spawn_depth = 2;
    source.max_spawn_depth = 2;
    source.runtime_profile.spawn_depth = 2;
    source.runtime_profile.max_spawn_depth = 2;
    // Preserve the existing actor/origin/session receipt while installing the depth-2 profile.
    guard.worker_records.get_mut(&source_id).unwrap().spec = source;
    let child = guard
        .spawn_background_with_assignment_options(
            Arc::clone(&manager),
            runtime,
            FleetRole::Scout,
            "fork leaf".to_string(),
            SubAgentAssignment::new("fork leaf".to_string(), None),
            Some(vec![]),
            SubAgentSpawnOptions {
                resume_from_agent_id: Some(source_id),
                ..Default::default()
            },
            None,
        )
        .unwrap();
    let spec = &guard.worker_records[&child.agent_id].spec;
    assert_eq!(spec.spawn_depth, 2);
    assert_eq!(spec.max_spawn_depth, 2);
    assert_eq!(spec.runtime_profile.spawn_depth, 2);
    assert!(!spec.runtime_profile.can_spawn_child());
}

// ── #6282 tool-result cap tests ───────────────────────────────────────────

fn cap_tokens(n: u32) -> std::num::NonZeroU32 {
    std::num::NonZeroU32::new(n).expect("n > 0")
}

#[test]
fn hard_cap_passes_through_content_below_both_caps() {
    let content = "small".to_string();
    let capped = hard_cap_tool_result(content.clone(), cap_tokens(10_000));
    assert_eq!(capped, content);
    assert!(!capped.contains("truncated"));
}

#[test]
fn hard_cap_truncates_content_above_byte_cap_and_stamps_truncated_marker() {
    let content = "X".repeat(1_048_577); // 1 byte over the 1 MiB cap
    let capped = hard_cap_tool_result(content, cap_tokens(u32::MAX));
    assert!(capped.len() <= 1_048_576 + "\n[truncated: true]".len());
    assert!(capped.ends_with("\n[truncated: true]"));
    assert!(capped.starts_with('X'));
}

#[test]
fn hard_cap_truncates_content_above_token_cap() {
    // 10k tokens × 3 bytes/token = 30k byte cap. 100k chars should trigger it.
    let content = "A".repeat(100_000);
    let capped = hard_cap_tool_result(content, cap_tokens(10_000));
    // The effective cap is min(30k bytes, 1 MiB) = 30k bytes.
    let token_cap_bytes = 10_000usize.saturating_mul(3);
    assert!(capped.len() <= token_cap_bytes + "\n[truncated: true]".len());
    assert!(capped.ends_with("\n[truncated: true]"));
}

#[test]
fn hard_cap_truncates_at_valid_utf8_boundary() {
    // Build content where 1 MiB boundary falls mid-char.
    // '好' is 3 bytes in UTF-8.
    let mut content = String::new();
    let target = 1_048_576; // exactly at boundary
    while content.len() < target + 2 {
        content.push('好');
    }
    assert!(content.len() > target);
    let capped = hard_cap_tool_result(content, cap_tokens(u32::MAX));
    // Must be valid UTF-8 (no panic during slicing or display).
    assert!(capped.ends_with("\n[truncated: true]"));
    // The marker is ASCII; verify the rest is still valid UTF-8.
    let without_marker = &capped[..capped.len() - "\n[truncated: true]".len()];
    assert!(std::str::from_utf8(without_marker.as_bytes()).is_ok());
}

#[test]
fn hard_cap_respects_custom_max_output_tokens_nonzero() {
    let content = "X".repeat(10_000);
    // 100 tokens × 3 bytes = 300 byte cap — much tighter than default.
    let capped = hard_cap_tool_result(content.clone(), cap_tokens(100));
    assert!(capped.len() <= 300 + "\n[truncated: true]".len());
    assert!(capped.ends_with("\n[truncated: true]"));
}

#[test]
fn hard_cap_min_token_value_produces_three_byte_cap() {
    // NonZeroU32::MIN = 1 token → cap at 3 bytes.
    let content = "hello world".to_string();
    let capped = hard_cap_tool_result(content, std::num::NonZeroU32::MIN);
    assert!(capped.len() <= 3 + "\n[truncated: true]".len());
    assert!(capped.ends_with("\n[truncated: true]"));
}

fn switch_test_runtime(workspace: &std::path::Path, session: &str) -> SubAgentRuntime {
    let _ = rustls::crypto::ring::default_provider().install_default();
    let mut providers = codewhale_runtime::config::ProvidersConfig::default();
    providers.deepseek = codewhale_runtime::config::ProviderConfig {
        api_key: Some("deepseek-key".to_string()),
        ..Default::default()
    };
    providers.zai = codewhale_runtime::config::ProviderConfig {
        api_key: Some("zai-key".to_string()),
        ..Default::default()
    };
    providers.openrouter = codewhale_runtime::config::ProviderConfig {
        api_key: Some("openrouter-key".to_string()),
        ..Default::default()
    };
    let mut config: codewhale_runtime::config::Config = Default::default();
    config.provider = Some("deepseek".to_string());
    config.providers = Some(providers);
    let config = config.with_legacy_root(Some("deepseek-key".to_string()), None);
    let client = CodewhaleClient::new(&config).expect("multi-provider fixture client");
    let context = ToolContext::new(workspace.to_path_buf()).with_state_namespace(session);
    SubAgentRuntime::new(
        client,
        "deepseek-v4-flash".to_string(),
        context,
        false,
        None,
        Arc::new(RwLock::new(SubAgentManager::new(
            workspace.to_path_buf(),
            4,
        ))),
    )
    .with_api_config(config)
}

async fn running_worker_with_checkpoint(
    runtime: &mut SubAgentRuntime,
    workspace: &std::path::Path,
) -> String {
    runtime.cancel_token.cancel();
    let manager = runtime.manager.clone();
    let session = runtime.context.state_namespace.clone();
    let mut guard = manager.write().await;
    let id = guard
        .insert_test_running_direct_child_in_origin(
            "running-worker",
            workspace,
            workspace,
            &session,
        )
        .unwrap();
    guard.assign_test_session_owner(&id, &session);
    let messages = vec![Message {
        role: Role::User,
        content: vec![ContentBlock::Text {
            text: "HISTORY_CANARY prior work must survive the switch".to_string(),
            cache_control: None,
        }],
    }];
    guard.agents.get_mut(&id).unwrap().checkpoint = Some(build_subagent_checkpoint(
        &id,
        "step checkpoint",
        &messages,
        1,
        true,
    ));
    id
}

#[tokio::test]
async fn switch_model_rejects_invalid_provider_and_leaves_the_running_worker_alive() {
    let tmp = tempdir().unwrap();
    let _home = crate::test_support::SealedHome::at(tmp.path());
    let _live = crate::provider_lake::lock_live_snapshot();
    crate::provider_lake::clear_live_snapshot();
    let mut runtime = switch_test_runtime(tmp.path(), "switch-reject");
    let worker_id = running_worker_with_checkpoint(&mut runtime, tmp.path()).await;
    let manager = runtime.manager.clone();
    let context = runtime.context.clone();
    let tool = AgentTool::new(manager.clone(), runtime);
    let before = {
        let guard = manager.read().await;
        (
            guard.agents.len(),
            guard.worker_records.len(),
            guard.agents.get(&worker_id).unwrap().status.clone(),
        )
    };
    for (model, thinking) in [("not-a-provider/glm-5.2", "low"), ("z-ai/glm-5.2", "bogus")] {
        let error = tool
            .execute(
                json!({
                    "action": "switch_model",
                    "agent_id": worker_id,
                    "model": model,
                    "thinking": thinking,
                    "reason": "route validation"
                }),
                &context,
            )
            .await
            .unwrap_err();
        assert!(!error.to_string().is_empty());
    }
    manager
        .write()
        .await
        .agents
        .get_mut(&worker_id)
        .unwrap()
        .checkpoint = None;
    let error = tool
        .execute(
            json!({
                "action": "switch_model",
                "agent_id": worker_id,
                "model": "z-ai/glm-5.2"
            }),
            &context,
        )
        .await
        .unwrap_err();
    assert!(
        error.to_string().contains("no continuable checkpoint"),
        "{error}"
    );
    let guard = manager.read().await;
    assert_eq!(
        guard.agents.get(&worker_id).unwrap().status,
        SubAgentStatus::Running
    );
    assert_eq!(guard.agents.len(), before.0);
    assert_eq!(guard.worker_records.len(), before.1);
    assert_eq!(guard.agents.get(&worker_id).unwrap().status, before.2);
}

#[tokio::test]
async fn switch_model_keeps_history_and_exact_wire_id_for_both_model_spellings() {
    for (target, expected_provider, expected_wire) in [
        ("z-ai/glm-5.2", "zai", "GLM-5.2"),
        ("openrouter/z-ai/glm-5.2", "openrouter", "z-ai/glm-5.2"),
    ] {
        let tmp = tempdir().unwrap();
        let _home = crate::test_support::SealedHome::at(tmp.path());
        let _live = crate::provider_lake::lock_live_snapshot();
        crate::provider_lake::clear_live_snapshot();
        let mut runtime = switch_test_runtime(tmp.path(), "switch-accept");
        let worker_id = running_worker_with_checkpoint(&mut runtime, tmp.path()).await;
        let manager = runtime.manager.clone();
        let context = runtime.context.clone();
        let tool = AgentTool::new(manager.clone(), runtime);
        let result = tool
            .execute(
                json!({
                    "action": "switch_model",
                    "agent_id": worker_id,
                    "model": target,
                    "thinking": "low",
                    "reason": "provider 429"
                }),
                &context,
            )
            .await
            .unwrap_or_else(|error| panic!("{target} switch failed: {error}"));
        let payload: Value = serde_json::from_str(&result.content).unwrap();
        assert_eq!(payload["continued_from_checkpoint"], true, "{payload}");
        let new_id = payload["agent_id"].as_str().unwrap().to_string();
        assert_ne!(new_id, worker_id);
        let guard = manager.read().await;
        assert!(matches!(
            guard.agents.get(&worker_id).unwrap().status,
            SubAgentStatus::Interrupted(_)
        ));
        let record = guard
            .worker_records
            .get(&new_id)
            .expect("resumed worker record");
        assert_eq!(record.spec.model, expected_wire);
        let receipt = record
            .spec
            .child_route
            .as_ref()
            .expect("switched route receipt");
        assert_eq!(receipt.provider_id, expected_provider);
        assert_eq!(receipt.model_id, expected_wire);
        assert!(receipt.effective_reasoning.is_some(), "{receipt:?}");
        let manifest = record
            .spec
            .launch_manifest
            .as_ref()
            .expect("resume manifest");
        assert_eq!(
            manifest.resume_from_agent_id.as_deref(),
            Some(worker_id.as_str())
        );
        assert!(
            manifest.prompt.contains("HISTORY_CANARY"),
            "{}",
            manifest.prompt
        );
    }
}

fn test_agent_schema() -> Value {
    let tmp = tempdir().unwrap();
    let manager = new_shared_subagent_manager(tmp.path().to_path_buf(), 1);
    AgentTool::new(manager, stub_runtime()).input_schema()
}

#[test]
fn workflow_explore_response_schema_replaces_the_scout_contract() {
    let schema = json!({
        "type": "object",
        "properties": {"summary": {"type": "string"}},
        "required": ["summary"]
    });
    let assignment = SubAgentAssignment::new("inspect the parser".into(), None);
    let context = ToolContext::new(std::env::temp_dir());
    let prompt = build_subagent_system_prompt_with_memory_for_contract(
        &FleetRole::Scout,
        &assignment,
        &context,
        false,
    );
    assert!(prompt.contains("Fleet scout"));
    assert!(!prompt.contains("## Output contract"));
    assert!(!prompt.contains("### SUMMARY"));
    assert!(!prompt.contains("### EVIDENCE"));
    assert!(!prompt.contains("<codewhale:subagent.done>"));
    assert!(!prompt.contains("Verify-before-return"));
    let json_contract = format!("{prompt}{}", engine::response_schema_contract(&schema));
    assert!(
        json_contract
            .contains("return exactly one JSON value matching the following response schema")
    );
    assert!(json_contract.contains("\"summary\""));
    assert_eq!(json_contract.matches("## Output contract").count(), 0);

    let ordinary =
        build_subagent_system_prompt_with_memory(&FleetRole::Scout, &assignment, &context);
    assert!(ordinary.contains("## Output contract (scout)"));
    assert!(ordinary.contains("<codewhale:subagent.done>"));
    assert!(!ordinary.contains("For this read-only Workflow task"));
}

#[tokio::test]
async fn maximum_depth_read_only_worker_never_advertises_starting_children() {
    let tmp = tempdir().unwrap();
    let _home = crate::test_support::SealedHome::at(tmp.path());
    let mut runtime = stub_runtime();
    runtime.context = ToolContext::new(tmp.path().to_path_buf()).with_state_namespace("depth-max");
    runtime.worker_profile = WorkerRuntimeProfile::for_role(FleetRole::Scout);
    runtime.spawn_depth = runtime.max_spawn_depth;
    runtime = runtime.with_fleet_coordination(true);
    let probe = ChildCoreProbe::new(
        runtime,
        FleetRole::Scout,
        None,
        crate::tools::todo::new_shared_todo_list(),
        crate::tools::plan::new_shared_plan_state(),
    );
    let tool = probe
        .tools_for_model(&FleetRole::Scout)
        .into_iter()
        .find(|tool| tool.name == "agent")
        .expect("fleet-coordinating leaf keeps the agent tool");
    let actions: Vec<&str> = tool.input_schema["properties"]["action"]["enum"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(Value::as_str)
        .collect();
    assert!(!actions.contains(&"start"), "{actions:?}");
    assert!(actions.contains(&"post_board") && actions.contains(&"read_board"));
    assert!(!tool.description.contains("action=start"));
    assert!(!tool.description.contains("Start with action"));
    assert!(tool.description.contains("post_board"));
    let action_description = tool.input_schema["properties"]["action"]["description"]
        .as_str()
        .unwrap();
    assert!(!action_description.contains("start launches"));
    assert!(action_description.contains("post_board"));
    assert!(
        !tool.input_schema["dependentSchemas"]["action"]["anyOf"]
            .as_array()
            .unwrap()
            .iter()
            .any(|branch| branch["properties"]["action"]["const"] == "start")
    );

    let mut coordinator = stub_runtime().with_fleet_coordination(true);
    coordinator.context = ToolContext::new(tmp.path().to_path_buf()).with_state_namespace("coord");
    coordinator.worker_profile = WorkerRuntimeProfile::for_role(FleetRole::Worker);
    let coordinator_probe = ChildCoreProbe::new(
        coordinator,
        FleetRole::Worker,
        None,
        crate::tools::todo::new_shared_todo_list(),
        crate::tools::plan::new_shared_plan_state(),
    );
    let coordinator_tool = coordinator_probe
        .tools_for_model(&FleetRole::Worker)
        .into_iter()
        .find(|tool| tool.name == "agent")
        .expect("coordinator keeps the agent tool");
    let coordinator_actions: Vec<&str> =
        coordinator_tool.input_schema["properties"]["action"]["enum"]
            .as_array()
            .unwrap()
            .iter()
            .filter_map(Value::as_str)
            .collect();
    for expected in [
        "start",
        "roster",
        "status",
        "peek",
        "message",
        "followup",
        "interrupt",
        "wait",
        "claim",
        "release",
        "post_board",
        "read_board",
        "wait_board",
        "plan",
        "switch_model",
        "cancel",
    ] {
        assert!(
            coordinator_actions.contains(&expected),
            "missing {expected}"
        );
    }
    assert!(
        coordinator_tool
            .description
            .contains("Start with action=start and prompt")
    );
    assert!(coordinator_tool.description.contains("Examples:"));
    let coordinator_action_description =
        coordinator_tool.input_schema["properties"]["action"]["description"]
            .as_str()
            .unwrap();
    assert!(coordinator_action_description.contains("start launches a worker"));
    assert!(coordinator_action_description.contains("switch_model resumes a worker"));
    let schema = test_agent_schema();
    assert_eq!(
        schema["properties"]["action"]["enum"],
        json!(coordinator_actions)
    );
    assert!(
        AgentTool::new(
            new_shared_subagent_manager(tmp.path().to_path_buf(), 1),
            stub_runtime()
        )
        .description()
        .contains("Start with action=start and prompt")
    );
}
