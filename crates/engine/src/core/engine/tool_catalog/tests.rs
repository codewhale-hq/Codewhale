use super::prepare_tools_for_strict_mode;
use super::{
    CODE_EXECUTION_DESCRIPTION, DEFAULT_ACTIVE_NATIVE_TOOLS, ToolMode,
    allowlist_is_native_file_and_shell_only, apply_mcp_tool_deferral, apply_native_tool_deferral,
    build_model_tool_catalog_with_surface, default_synthetic_catalog_tool_names,
    ensure_advanced_tooling, execute_tool_search_with_cache, initial_active_tools,
    is_synthetic_catalog_tool, remove_evicted_cache_activations, requested_tool_mode,
    tool_matches_any_rule,
};
use crate::core::session::ToolActivationCache;
use codewhale_config::AppMode;
use codewhale_models::Tool;
use serde_json::json;
use std::collections::{BTreeSet, HashSet};

fn tool(name: &str) -> Tool {
    Tool {
        tool_type: None,
        name: name.to_string(),
        description: format!("{name} test tool"),
        input_schema: json!({"type": "object", "properties": {}}),
        allowed_callers: None,
        defer_loading: None,
        input_examples: None,
        strict: None,
        cache_control: None,
    }
}

#[test]
fn regex_search_keeps_name_and_full_schema_matches_in_catalog_order() {
    let mut first = tool("Άλφα");
    first.description = "First description".into();
    first.input_schema = json!({"properties":{"liveState":{"enum":["ColdStorage"]}}});
    let mut second = tool("Second");
    second.input_schema = first.input_schema.clone();
    let catalog = [first, second];
    for (query, limit, expected) in [
        ("^ΆΛΦΑ$", 2, &["Άλφα"][..]),
        (
            r#""livestate":\{"enum":\["coldstorage"\]"#,
            2,
            &["Άλφα", "Second"],
        ),
        (r"^άλφα\nfirst description\n\{", 2, &["Άλφα"]),
        ("first description|second", 1, &["Άλφα"]),
    ] {
        assert_eq!(
            super::discover_tools_with_regex_in(catalog.iter(), query, limit).unwrap(),
            expected,
            "{query}"
        );
    }
}

/// The shared launcher applies policy only where enforcement is available.
/// The model-facing description must not promise unconditional isolation.
#[test]
fn code_execution_description_does_not_claim_process_sandboxing() {
    assert!(CODE_EXECUTION_DESCRIPTION.contains("local Python interpreter"));
    assert!(!CODE_EXECUTION_DESCRIPTION.contains("sandbox"));
}

/// Python output must match our UTF-8 decoder even with non-UTF-8 parent stdio.
#[tokio::test]
async fn code_execution_returns_utf8_stdout_and_stderr() {
    use crate::test_support::{EnvVarGuard, lock_test_env};
    use codewhale_dependencies::ExternalTool as _;

    let _env_lock = lock_test_env();
    if !codewhale_dependencies::Python::available() {
        return;
    }
    let _encoding = EnvVarGuard::set("PYTHONIOENCODING", "gbk");
    let tmp = tempfile::tempdir().expect("tempdir");
    let result = super::execute_code_execution_tool(
        &json!({"code": r#"import sys; print("\u4e2d\u6587"); print("\u9519\u8bef", file=sys.stderr)"#}),
        tmp.path(),
        &crate::tools::spec::ToolContext::new(tmp.path()),
    )
    .await
    .expect("code execution should run");
    let payload = result.metadata.expect("payload");
    assert_eq!(
        (
            payload["stdout"].as_str().map(str::trim_end),
            payload["stderr"].as_str().map(str::trim_end),
        ),
        (Some("中文"), Some("错误")),
    );
}

/// The published synthetic-name list and the predicate that classifies a
/// catalog entry as synthetic must agree. A name that appears in the list
/// but is not classified synthetic would let the request projection report
/// a provenance the engine itself disputes.
#[test]
fn published_synthetic_names_agree_with_the_synthetic_predicate() {
    let names = default_synthetic_catalog_tool_names();
    assert!(!names.is_empty());
    for name in &names {
        assert!(
            is_synthetic_catalog_tool(name),
            "'{name}' is published as synthetic but the predicate disagrees"
        );
    }
    let mut sorted = names.clone();
    sorted.sort();
    sorted.dedup();
    assert_eq!(names, sorted, "the list must be sorted and deduplicated");

    // MCP names resolve through the real pool, so they are deliberately
    // absent here even though the predicate accepts them.
    assert!(!names.iter().any(|name| name.starts_with("mcp_")));

    // `multi_tool_use.parallel` is a call name, never a catalog entry, so
    // it has no catalog provenance and must not be published as synthetic.
    assert!(!names.iter().any(|name| name == "multi_tool_use.parallel"));
}

#[test]
fn first_turn_surface_is_stable_across_plan_work_and_operate() {
    assert_eq!(
        DEFAULT_ACTIVE_NATIVE_TOOLS,
        &[
            "read",
            "write",
            "edit",
            "list_dir",
            "file_search",
            "grep_files",
            "bash",
            "agent",
            "todo_write",
            "task_shell_wait",
            "retrieve_tool_result",
            "create_goal",
            "present",
            "load_skill"
        ]
    );
    let expected = [
        "agent",
        "bash",
        "create_goal",
        "edit",
        "file_search",
        "grep_files",
        "list_dir",
        "load_skill",
        "present",
        "read",
        "retrieve_tool_result",
        "task_shell_wait",
        "todo_write",
        "tool_search",
        "write",
    ]
    .into_iter()
    .map(str::to_string)
    .collect::<BTreeSet<_>>();
    let mut expected_prefix = None;
    for mode in [AppMode::Plan, AppMode::Agent] {
        let mut catalog = [
            "read",
            "write",
            "edit",
            "list_dir",
            "file_search",
            "grep_files",
            "bash",
            "agent",
            "workflow",
            "todo_write",
            "create_goal",
            "get_goal",
            "update_goal",
            "task_shell_wait",
            "retrieve_tool_result",
            "present",
            "Git",
            "Run",
            "tasks",
            "load_skill",
        ]
        .into_iter()
        .map(tool)
        .collect::<Vec<_>>();
        let always_load = HashSet::new();
        apply_native_tool_deferral(&mut catalog, &always_load);
        ensure_advanced_tooling(&mut catalog, mode, &always_load, ToolMode::Direct);
        let active_names = initial_active_tools(&catalog);
        let active = active_names.iter().cloned().collect::<BTreeSet<_>>();
        assert_eq!(active, expected, "{mode:?}");
        let prefix = serde_json::to_string(&super::active_tools_for_step(&catalog, &active_names))
            .expect("serialize first-turn tool prefix");
        if let Some(expected) = &expected_prefix {
            assert_eq!(&prefix, expected, "{mode:?} must preserve schema bytes");
        } else {
            expected_prefix = Some(prefix);
        }
    }
}

#[test]
fn eager_workflow_still_respects_command_allow_and_deny_gates() {
    for mode in [AppMode::Plan, AppMode::Agent] {
        for (allow, deny, expected) in [
            (None, None, true),
            (Some("read"), None, false),
            (Some("workflow"), None, true),
            (None, Some("workflow"), false),
            (Some("workflow"), Some("workflow"), false),
        ] {
            let always_load = HashSet::from(["workflow".to_string()]);
            let catalog = build_model_tool_catalog_with_surface(
                ["read", "agent", "workflow"]
                    .into_iter()
                    .map(tool)
                    .collect(),
                Vec::new(),
                mode,
                &always_load,
                crate::model_profile::ToolSurfaceBudget::Standard,
            );
            let policy = super::ToolSurfacePolicy::new(
                crate::tools::ToolRegistry::new(crate::tools::ToolContext::for_empty_registry()),
                Some(catalog),
                mode,
                &always_load,
                false,
                allow.map(|name| vec![name.to_string()]),
                deny.map(|name| vec![name.to_string()]),
                None,
                ToolMode::Direct,
            );
            assert_eq!(policy.allows_tool("workflow"), expected);
            assert_eq!(policy.active_names.contains("workflow"), expected);
            assert_eq!(
                policy.catalog.iter().any(|tool| tool.name == "workflow"),
                expected
            );
        }
    }
}

#[test]
fn mcp_tools_are_searchable_not_eager_in_every_mode() {
    for mode in [AppMode::Plan, AppMode::Agent] {
        let mut catalog = vec![tool("read_mcp_resource"), tool("mcp_acme_lookup")];
        apply_mcp_tool_deferral(&mut catalog, mode, &HashSet::new());
        assert!(
            catalog
                .iter()
                .all(|definition| definition.defer_loading == Some(true)),
            "{mode:?}: {catalog:?}"
        );
    }
}

#[test]
fn cache_eviction_does_not_hide_a_tool_that_became_eager() {
    let mut catalog = vec![tool("promoted")];
    catalog[0].defer_loading = Some(true);
    let mut cache = ToolActivationCache::default();
    cache.activate(&catalog, &["promoted".to_string()]);

    catalog[0].defer_loading = Some(false);
    let mut active = initial_active_tools(&catalog);
    let evicted = cache.revalidate(&catalog);
    remove_evicted_cache_activations(&catalog, &mut active, evicted);

    assert!(active.contains("promoted"));
    assert_eq!(cache.names().count(), 0);
}

#[test]
fn successful_cached_execution_updates_lru_without_granting_uncached_names() {
    let max = crate::core::session::TOOL_ACTIVATION_CACHE_MAX_NAMES;
    let catalog = (0..=max)
        .map(|index| {
            let mut definition = tool(&format!("deferred-{index}"));
            definition.defer_loading = Some(true);
            definition
        })
        .collect::<Vec<_>>();
    let mut cache = ToolActivationCache::default().with_eviction(true);
    let first = (0..max)
        .map(|index| format!("deferred-{index}"))
        .collect::<Vec<_>>();
    let mut active = HashSet::new();
    let delta = cache.activate(&catalog, &first);
    active.extend(delta.admitted);

    let oldest = format!("deferred-{}", max - 1);
    let next_oldest = format!("deferred-{}", max - 2);
    assert!(cache.record_use(&oldest));
    let delta = cache.activate(&catalog, &[format!("deferred-{max}")]);
    remove_evicted_cache_activations(&catalog, &mut active, delta.evicted);
    active.extend(delta.admitted);
    // The batch is ranked best-first; using its oldest retained match
    // promotes it ahead of the next batch without granting an unseen tool.
    assert!(cache.names().any(|name| name == oldest));
    assert!(cache.names().any(|name| name == "deferred-0"));
    assert!(!cache.names().any(|name| name == next_oldest));

    assert!(!cache.record_use("never-activated"));
    assert!(!active.contains("never-activated"));
}

#[test]
fn search_admissions_are_pinned_against_a_later_search_in_the_same_turn() {
    let max = crate::core::session::TOOL_ACTIVATION_CACHE_MAX_NAMES;
    let stale = (0..max - 4)
        .map(|index| format!("stale_{index}"))
        .collect::<Vec<_>>();
    let group = |prefix: &str| (1..=4).map(|n| format!("{prefix}_{n}")).collect::<Vec<_>>();
    let mut catalog = Vec::new();
    for name in stale.iter().chain(&group("alpha")).chain(&group("beta")) {
        let mut definition = tool(name);
        definition.defer_loading = Some(true);
        catalog.push(definition);
    }
    let mut active = initial_active_tools(&catalog);
    let mut cache = ToolActivationCache::default().with_eviction(true);
    cache.activate(&catalog, &stale);
    for name in &stale {
        cache.record_use(name);
    }
    cache.begin_turn();
    cache.begin_turn();

    for prefix in ["alpha", "beta"] {
        execute_tool_search_with_cache(
            codewhale_tools::names::TOOL_SEARCH_NAME,
            &json!({"query": format!("^{prefix}_"), "match": "regex"}),
            &catalog,
            &mut active,
            &mut cache,
        )
        .expect("tool search should succeed");
    }

    let retained = cache.names().collect::<HashSet<_>>();
    for name in group("alpha") {
        assert!(retained.contains(name.as_str()), "{name} was evicted");
    }
    for name in group("beta") {
        assert!(retained.contains(name.as_str()), "{name} was not admitted");
    }
}

#[test]
fn searching_for_an_eager_tool_is_not_reported_as_cache_rejected() {
    let mut catalog = vec![tool("read")];
    catalog[0].defer_loading = Some(false);
    let mut active = initial_active_tools(&catalog);
    let mut cache = ToolActivationCache::default();

    let result = execute_tool_search_with_cache(
        codewhale_tools::names::TOOL_SEARCH_NAME,
        &json!({"query": "read"}),
        &catalog,
        &mut active,
        &mut cache,
    )
    .expect("tool search should succeed");

    let metadata = result.metadata.expect("search metadata");
    assert_eq!(metadata["tool_references"], json!([]));
    assert_eq!(metadata["unavailable_tool_references"], json!([]));
    assert!(active.contains("read"));
    assert_eq!(cache.names().count(), 0);
}

#[test]
fn regex_search_matches_displayed_tool_names_case_insensitively() {
    let mut catalog = vec![tool("read"), tool("Web"), tool("automation")];
    catalog[1].defer_loading = Some(true);
    catalog[2].defer_loading = Some(true);
    let mut active = initial_active_tools(&catalog);
    let mut cache = ToolActivationCache::default();

    let result = execute_tool_search_with_cache(
        codewhale_tools::names::TOOL_SEARCH_NAME,
        &json!({"query": "^(automation|Web)$", "match": "regex"}),
        &catalog,
        &mut active,
        &mut cache,
    )
    .expect("tool search should succeed");

    let metadata = result.metadata.expect("search metadata");
    assert_eq!(metadata["tool_references"], json!(["Web", "automation"]));

    let err = execute_tool_search_with_cache(
        codewhale_tools::names::TOOL_SEARCH_NAME,
        &json!({"query": "[unclosed", "match": "regex"}),
        &catalog,
        &mut active,
        &mut cache,
    )
    .expect_err("invalid regex should fail")
    .to_string();
    assert!(err.contains("[unclosed"), "{err}");
    assert!(!err.contains("(?i)"), "{err}");
}

#[test]
fn allow_and_deny_rules_cover_visible_and_hidden_compat_aliases_symmetrically() {
    for family in [
        &["read", "read_file"][..],
        &["write", "write_file"][..],
        &["edit", "edit_file"][..],
        &["bash", "Bash", "exec_shell"][..],
    ] {
        for rule in family {
            let rules = vec![(*rule).to_string()];
            for tool_name in family {
                assert!(
                    tool_matches_any_rule(&rules, tool_name),
                    "rule {rule:?} should cover alias {tool_name:?}"
                );
            }
        }
    }

    assert!(tool_matches_any_rule(&["exec_shell*".to_string()], "bash"));
    assert!(tool_matches_any_rule(
        &["exec_shell*".to_string()],
        "exec_shell_wait"
    ));
    for primitive in ["read", "write", "edit"] {
        assert!(tool_matches_any_rule(&["File".to_string()], primitive));
    }
    assert!(!tool_matches_any_rule(&["read".to_string()], "write"));
}

#[test]
fn native_file_and_shell_allowlist_can_skip_mcp_startup() {
    let native = ["bash", "read", "write", "edit"].map(str::to_string);
    assert!(allowlist_is_native_file_and_shell_only(Some(&native)));
    assert!(!allowlist_is_native_file_and_shell_only(None));
}

#[test]
fn unknown_and_wildcard_allowlists_keep_mcp_startup() {
    for rule in ["mcp_github_list_prs", "mcp_*", "m*", "*", "other_tool"] {
        assert!(
            !allowlist_is_native_file_and_shell_only(Some(&[rule.to_string()])),
            "{rule} may admit an MCP-backed tool"
        );
    }
}

#[test]
fn compact_surface_keeps_agent_eager_defers_workflow() {
    let catalog = build_model_tool_catalog_with_surface(
        [
            "read",
            "write",
            "edit",
            "bash",
            "agent",
            "workflow",
            "todo_write",
        ]
        .into_iter()
        .map(tool)
        .collect(),
        Vec::new(),
        AppMode::Agent,
        &HashSet::new(),
        crate::model_profile::ToolSurfaceBudget::Compact,
    );

    for (name, deferred) in [("agent", false), ("workflow", true)] {
        assert_eq!(
            catalog
                .iter()
                .find(|definition| definition.name == name)
                .and_then(|definition| definition.defer_loading),
            Some(deferred),
            "{name}"
        );
    }
}

#[test]
fn compact_surface_budget_defers_secondary_eager_tools_and_keeps_core_loop_eager() {
    let catalog = build_model_tool_catalog_with_surface(
        [
            "bash",
            "read",
            "edit",
            "write",
            "create_goal",
            "present",
            "list_dir",
            "file_search",
            "task_shell_wait",
            "retrieve_tool_result",
        ]
        .into_iter()
        .map(tool)
        .collect(),
        Vec::new(),
        AppMode::Agent,
        &HashSet::new(),
        crate::model_profile::ToolSurfaceBudget::Compact,
    );

    for name in ["bash", "read", "edit", "write"] {
        assert_eq!(
            catalog
                .iter()
                .find(|definition| definition.name == name)
                .and_then(|definition| definition.defer_loading),
            Some(false),
            "{name} should stay eager in Compact"
        );
    }
    for name in [
        "create_goal",
        "present",
        "list_dir",
        "file_search",
        "task_shell_wait",
        "retrieve_tool_result",
    ] {
        assert_eq!(
            catalog
                .iter()
                .find(|definition| definition.name == name)
                .and_then(|definition| definition.defer_loading),
            Some(true),
            "{name} should defer in Compact"
        );
    }
}

/// The per-tool Registry paragraph is gone; the catalog builder must leave the
/// shell tool's description exactly as the registry produced it, so the KV
/// prefix stays byte-stable and there is one Registry authority (the prompt).
#[test]
fn catalog_build_does_not_append_registry_guidance_to_the_shell_tool() {
    let described = tool("bash");
    let catalog = build_model_tool_catalog_with_surface(
        vec![described.clone()],
        Vec::new(),
        AppMode::Agent,
        &HashSet::new(),
        crate::model_profile::ToolSurfaceBudget::Standard,
    );

    let shell = catalog
        .iter()
        .find(|definition| definition.name == "bash")
        .expect("shell tool");
    assert_eq!(shell.description, described.description);
    assert!(!shell.description.contains("registry_sync"));
}

#[test]
fn requested_tool_mode_prefers_model_hint_then_flag_then_direct() {
    use codewhale_runtime::features::{Feature, Features};

    // Direct execution with tool_search is the default; `[features]
    // code_mode = true` opts into eager execute_tools.
    let default_features = Features::with_defaults();
    assert_eq!(
        requested_tool_mode(None, &default_features),
        ToolMode::Direct
    );

    let mut code_mode = Features::with_defaults();
    code_mode.enable(Feature::CodeMode);
    assert_eq!(requested_tool_mode(None, &code_mode), ToolMode::CodeMode);

    // Model metadata wins over config, in both directions (Codex parity).
    assert_eq!(
        requested_tool_mode(Some(ToolMode::Direct), &code_mode),
        ToolMode::Direct
    );
    assert_eq!(
        requested_tool_mode(Some(ToolMode::CodeMode), &default_features),
        ToolMode::CodeMode
    );
}

#[test]
fn tool_search_is_offered_only_where_execute_tools_is_not_eager() {
    let surface = |mode: AppMode, tool_mode: ToolMode, allowed: Option<Vec<String>>| {
        let mut catalog = vec![tool("read"), tool("write")];
        apply_native_tool_deferral(&mut catalog, &HashSet::new());
        crate::tools::registry::apply_tool_cache_breakpoint(&mut catalog);
        super::ToolSurfacePolicy::new(
            crate::tools::ToolRegistry::new(crate::tools::ToolContext::for_empty_registry()),
            Some(catalog),
            mode,
            &HashSet::new(),
            false,
            allowed,
            None,
            None,
            tool_mode,
        )
    };
    let allow = Some(vec!["execute_tools".to_string(), "read".to_string()]);
    for (mode, tool_mode, allowed, searches) in [
        (AppMode::Agent, ToolMode::CodeMode, None, false),
        (AppMode::Agent, ToolMode::CodeMode, allow, false),
        (AppMode::Agent, ToolMode::Direct, None, true),
        (AppMode::Plan, ToolMode::CodeMode, None, false),
        (AppMode::Plan, ToolMode::Direct, None, true),
    ] {
        let policy = surface(mode, tool_mode, allowed);
        let label = format!("{mode:?} {tool_mode:?}");
        assert_eq!(
            policy.catalog.iter().any(|t| t.name == "tool_search"),
            searches,
            "{label}"
        );
        assert!(
            policy.catalog.iter().any(|t| t.name == "execute_tools"),
            "{label}"
        );
        let active = policy.active.expect("tools field");
        assert_eq!(
            active.iter().any(|t| t.name == "tool_search"),
            searches,
            "{label}"
        );
        assert_eq!(
            active.iter().filter(|t| t.cache_control.is_some()).count(),
            1,
            "{label}"
        );
    }
}

/// A timed-out or cancelled `code_execution` kills the interpreter and what the
/// script started; a bare `output()` left both running.
#[cfg(unix)]
#[tokio::test]
async fn dropped_code_execution_kills_the_interpreter_tree() {
    if codewhale_dependencies::resolve_python_interpreter().is_none() {
        return;
    }
    let tmp = tempfile::tempdir().expect("tempdir");
    let pid_file = tmp.path().join("grandchild.pid");
    let code = format!(
        "import subprocess\np = subprocess.Popen(['sleep', '300'])\nopen({:?}, 'w').write(str(p.pid))\np.wait()\n",
        pid_file.display().to_string()
    );
    let input = json!({ "code": code });
    let context = crate::tools::spec::ToolContext::new(tmp.path());
    let run = super::execute_code_execution_tool(&input, tmp.path(), &context);
    let grandchild = codewhale_runtime::process_tree::drop_once_pid_written(run, &pid_file).await;
    assert!(
        codewhale_runtime::process_tree::wait_for_pid_exit(
            grandchild,
            std::time::Duration::from_secs(5)
        ),
        "a process the script started outlived the dropped code_execution call"
    );
}

fn test_tool(name: &str, input_schema: serde_json::Value) -> Tool {
    Tool {
        input_schema,
        ..tool(name)
    }
}

#[test]
fn strict_mode_applies_per_tool_in_mixed_catalog() {
    let mut tools = vec![
        test_tool(
            "lookup",
            json!({
                "type": "object",
                "properties": {
                    "query": {"type": "string"}
                },
                "required": []
            }),
        ),
        test_tool(
            "either",
            json!({
                "type": "object",
                "properties": {
                    "a": {"type": "string"},
                    "b": {"type": "string"}
                },
                "anyOf": [
                    {"required": ["a"]},
                    {"required": ["b"]}
                ]
            }),
        ),
        test_tool(
            "nested",
            json!({
                "type": "object",
                "properties": {
                    "value": {
                        "oneOf": [
                            {"type": "string"},
                            {"type": "integer"}
                        ]
                    }
                }
            }),
        ),
    ];

    assert!(!prepare_tools_for_strict_mode(&mut tools));
    assert_eq!(tools[0].strict, Some(true));
    assert_eq!(tools[0].input_schema["required"], json!([]));
    assert!(tools[0].input_schema.get("additionalProperties").is_none());
    assert_eq!(tools[1].strict, None);
    assert!(tools[1].input_schema.get("anyOf").is_some());
    assert_eq!(tools[2].strict, None);
    assert!(
        tools[2].input_schema["properties"]["value"]
            .get("oneOf")
            .is_some()
    );
}

#[test]
fn strict_mode_rejects_nested_unsupported_composition() {
    let mut tools = vec![Tool {
        tool_type: None,
        name: "nested".to_string(),
        description: "Nested oneOf".to_string(),
        input_schema: json!({
            "type": "object",
            "properties": {
                "value": {
                    "oneOf": [
                        {"type": "string"},
                        {"type": "integer"}
                    ]
                }
            }
        }),
        allowed_callers: None,
        defer_loading: None,
        input_examples: None,
        strict: None,
        cache_control: None,
    }];

    assert!(!prepare_tools_for_strict_mode(&mut tools));
    assert_eq!(tools[0].strict, None);
}

#[test]
fn strict_mode_leaves_dependent_schema_tools_non_strict() {
    let schema = json!({
        "type": "object",
        "properties": {
            "action": {"type": "string"},
            "message": {"type": "string"}
        },
        "dependentSchemas": {
            "action": {
                "properties": {"message": {}},
                "required": ["message"]
            }
        }
    });
    let mut tools = vec![test_tool("agent", schema.clone())];

    assert!(!prepare_tools_for_strict_mode(&mut tools));
    assert_eq!(tools[0].strict, None);
    assert_eq!(tools[0].input_schema, schema);
}

#[test]
fn strict_mode_marks_compatible_tools_strict() {
    let mut tools = vec![Tool {
        tool_type: None,
        name: "lookup".to_string(),
        description: "Lookup".to_string(),
        input_schema: json!({
            "type": "object",
            "properties": {
                "query": {"type": "string"}
            },
            "required": []
        }),
        allowed_callers: None,
        defer_loading: None,
        input_examples: None,
        strict: None,
        cache_control: None,
    }];

    assert!(prepare_tools_for_strict_mode(&mut tools));
    assert_eq!(tools[0].strict, Some(true));
    assert_eq!(tools[0].input_schema["required"], json!([]));
    assert!(tools[0].input_schema.get("additionalProperties").is_none());
}

#[test]
fn deferred_toolbox_snapshot_uses_the_names_in_provider_schemas() {
    let message = crate::runtime_handoff::deferred_toolbox_runtime_message(&[
        "mcp_plugin-12-computer-use-computer_browser",
        "mcp_example-server_inspect",
        "read",
    ]);
    assert_eq!(
        crate::runtime_handoff::deferred_toolbox_tools(&message).unwrap(),
        [
            "computer_use-browser",
            "mcp_example--server_inspect",
            "read"
        ]
    );
}

#[test]
fn deferred_toolbox_runtime_message_is_minimal_and_roundtrips_with_legacy_meta() {
    let message = crate::runtime_handoff::deferred_toolbox_runtime_message(&["Git", "Web"]);
    assert!(codewhale_models::turn_classify::is_runtime_owned_user_message(&message));
    assert_eq!(message.content.len(), 2);
    let meta = match &message.content[1] {
        codewhale_models::ContentBlock::Text { text, .. } => text.as_str(),
        other => panic!("expected text metadata block, got {other:?}"),
    };
    assert_eq!(
        meta,
        "<turn_meta>\nInput provenance: runtime (non-authoritative)\n</turn_meta>"
    );
    assert!(!meta.contains("Current local date:"));
    assert!(!meta.contains("Repo Working Set"));
    assert_eq!(
        crate::runtime_handoff::deferred_toolbox_tools(&message),
        Some(vec!["Git".to_string(), "Web".to_string()])
    );

    let legacy = codewhale_models::Message {
        role: codewhale_models::Role::User,
        content: vec![
            codewhale_models::ContentBlock::Text {
                text: r#"{"type":"current_deferred_toolbox","active_deferred_tools":["Run"]}"#
                    .to_string(),
                cache_control: None,
            },
            codewhale_models::ContentBlock::Text {
                text: "<turn_meta>\nCurrent local date: 2026-11-18\nInput provenance: runtime (non-authoritative)\n## Repo Working Set\n</turn_meta>".to_string(),
                cache_control: None,
            },
        ],
    };
    assert_eq!(
        crate::runtime_handoff::deferred_toolbox_tools(&legacy),
        Some(vec!["Run".to_string()])
    );
}

#[test]
fn eager_wire_tools_never_enter_tool_search_or_activation_cache() {
    let mut catalog = vec![
        tool("mcp_demo_authenticate"),
        tool("mcp_demo_wait_for"),
        tool("mcp_demo_eager_active"),
        tool("mcp_demo_deferred_query"),
    ];
    let always_load = HashSet::from([
        "mcp_demo_authenticate".to_string(),
        "mcp_demo_wait*".to_string(),
    ]);
    apply_mcp_tool_deferral(&mut catalog, AppMode::Agent, &always_load);
    assert_eq!(catalog[0].defer_loading, Some(false));
    assert_eq!(catalog[1].defer_loading, Some(false));
    assert_eq!(catalog[2].defer_loading, Some(true));
    assert_eq!(catalog[3].defer_loading, Some(true));

    let mut active = initial_active_tools(&catalog);
    active.insert("mcp_demo_eager_active".to_string());
    let mut cache = ToolActivationCache::default();

    for query in ["authenticate", "wait", "eager_active", "mcp_demo"] {
        let result = execute_tool_search_with_cache(
            codewhale_tools::names::TOOL_SEARCH_NAME,
            &json!({"query": query, "match": "bm25"}),
            &catalog,
            &mut active,
            &mut cache,
        )
        .expect("search succeeds");
        let refs = result.metadata.expect("metadata")["tool_references"].clone();
        if query == "mcp_demo" {
            assert_eq!(refs, json!(["mcp_demo_deferred_query"]));
        } else {
            assert_eq!(refs, json!([]), "query={query}");
        }
    }
    assert_eq!(
        cache.names().collect::<Vec<_>>(),
        vec!["mcp_demo_deferred_query"]
    );
}

#[test]
fn account_mcp_search_reports_the_active_schema_for_the_offered_name() {
    let canonical = "mcp_plugin-25-codewhale-account-plugins-codewhale-plugins_walk-open__whoami";
    let alias = "acct-mcp-walk--open__whoami";
    let mut catalog = [tool(canonical)];
    catalog[0].defer_loading = Some(false);
    let mut active = HashSet::from([canonical.to_owned()]);
    let mut cache = ToolActivationCache::default();
    for query in [alias, canonical, alias] {
        let result = execute_tool_search_with_cache(
            codewhale_tools::names::TOOL_SEARCH_NAME,
            &json!({"query":query,"match":"bm25"}),
            &catalog,
            &mut active,
            &mut cache,
        )
        .unwrap();
        let payload: serde_json::Value = serde_json::from_str(&result.content).unwrap();
        assert_eq!(
            payload["note"],
            "This tool is already active. Use its current schema."
        );
        assert_eq!(result.metadata.unwrap()["tool_references"], json!([]));
        assert_eq!(cache.names().count(), 0);
        assert!(!active.contains(alias));
    }
}

#[test]
fn account_mcp_program_search_matches_the_alias_and_returns_the_runtime_name() {
    let canonical = "mcp_plugin-25-codewhale-account-plugins-codewhale-plugins_walk-work__readItem";
    let catalog = [tool(canonical), tool("mcp_workspace_walk-work__readItem")];
    for (query, kind) in [
        ("acct-mcp-walk--work__readItem", "bm25"),
        ("^acct-mcp-walk--work__readItem$", "regex"),
    ] {
        let result = super::describe_tools_for_program(
            &json!({"mode":"search","query":query,"match":kind}),
            &catalog,
        )
        .unwrap();
        let payload: serde_json::Value = serde_json::from_str(&result.content).unwrap();
        assert_eq!(payload["total"], 1);
        assert_eq!(payload["tools"][0]["name"], canonical);
    }
}

#[test]
fn generic_mcp_search_round_trips_provider_names_without_admitting_a_literal_collision() {
    let canonical = "mcp_plugin-8-demo-mcp-demo_demo_ping";
    let provider = "mcp_plugin--8--demo--mcp--demo_demo_ping";
    let mut catalog = [
        tool(provider),
        tool("mcp_plugin-8-demo-mcp-demo_demo_PING"),
        tool(canonical),
    ];
    for entry in &mut catalog {
        entry.defer_loading = Some(true);
    }
    let retry = super::Admission::Search.readmission_reference(
        &catalog,
        canonical,
        String::new(),
        "evicted_tool_reference",
    );
    assert_eq!(retry["tool_name"], provider);
    for query in [
        json!({"query": provider}),
        json!({"query": format!("^{provider}$"), "match": "regex"}),
        retry["tool_search_input"].clone(),
    ] {
        let mut active = HashSet::new();
        let hit = execute_tool_search_with_cache(
            codewhale_tools::names::TOOL_SEARCH_NAME,
            &query,
            &catalog,
            &mut active,
            &mut ToolActivationCache::default(),
        )
        .unwrap();
        let result: serde_json::Value = serde_json::from_str(&hit.content).unwrap();
        assert_eq!(result["tool_references"][0]["tool_name"], provider);
        assert_eq!(hit.metadata.unwrap()["tool_references"], json!([canonical]));
        assert!(active.contains(canonical) && !active.contains(provider));
    }
}

#[test]
fn generic_mcp_search_only_folds_case_for_an_unambiguous_tool() {
    let mut catalog = [tool("mcp_order-api_Get"), tool("mcp_order-api_GET")];
    for entry in &mut catalog {
        entry.defer_loading = Some(true);
    }
    for tools in [&catalog[..], &catalog[..1]] {
        let mut active = HashSet::new();
        let hit = execute_tool_search_with_cache(
            codewhale_tools::names::TOOL_SEARCH_NAME,
            &json!({"query": "^mcp_order--api_get$", "match": "regex"}),
            tools,
            &mut active,
            &mut ToolActivationCache::default(),
        )
        .unwrap();
        let result: serde_json::Value = serde_json::from_str(&hit.content).unwrap();
        if tools.len() == 1 {
            assert_eq!(
                result["tool_references"][0]["tool_name"],
                "mcp_order--api_Get"
            );
            assert!(active.contains("mcp_order-api_Get"));
        } else {
            assert_eq!(result["tool_references"], json!([]));
            assert!(active.is_empty());
        }
    }
}

#[test]
fn computer_use_cold_search_explains_readiness_without_unrelated_tools() {
    let mut unrelated = tool("git_status");
    unrelated.defer_loading = Some(true);
    unrelated.description = "Use a computer to check git status.".into();
    let catalog = [unrelated];
    for (query, kind) in [
        ("Computer Use", "bm25"),
        ("computer_use-screenshot", "bm25"),
        ("^computer_use-screenshot$", "regex"),
    ] {
        let mut active = HashSet::new();
        let result = execute_tool_search_with_cache(
            codewhale_tools::names::TOOL_SEARCH_NAME,
            &json!({"query":query, "match":kind}),
            &catalog,
            &mut active,
            &mut ToolActivationCache::default(),
        )
        .unwrap();
        assert_eq!(result.metadata.unwrap()["tool_references"], json!([]));
        assert!(result.content.contains("connecting") && result.content.contains("/mcp"));
        assert!(!result.content.contains("git_status"));
        assert!(active.is_empty());
    }
}

#[test]
fn computer_use_retry_names_are_callable_on_their_advertised_surface() {
    let target = "mcp_plugin-12-computer-use-computer_browser";
    let mut browser = tool(target);
    browser.defer_loading = Some(true);
    let hydration = super::deferred_tool_schema_hydration_result(&browser, &json!({}));
    assert!(hydration.content.contains("computer_use-browser"));
    assert!(!hydration.content.contains("plugin-12"));
    let retry = super::Admission::Search.readmission_reference(
        std::slice::from_ref(&browser),
        target,
        String::new(),
        "evicted_tool_reference",
    );
    assert_eq!(retry["tool_name"], "computer_use-browser");
    assert!(!retry.to_string().contains("plugin-12"));
    let query = retry["tool_search_input"]["query"].as_str().unwrap();
    let matches = super::discover_tools_with_regex_in(std::iter::once(&browser), query, 1).unwrap();
    assert_eq!(matches, [target]);
    let load = super::Admission::ProgramLoad.readmission_reference(
        std::slice::from_ref(&browser),
        target,
        String::new(),
        "unavailable_tool_reference",
    );
    assert_eq!(load["tool_name"], "computer_use.browser");
    let conflict = [browser.clone(), tool("mcp_computer_use_browser")];
    let retry = super::Admission::ProgramLoad.readmission_reference(
        &conflict,
        target,
        String::new(),
        "evicted_tool_reference",
    );
    assert_eq!(retry["tool_name"], target);
    assert_eq!(
        super::program_target(&conflict, retry["tool_name"].as_str().unwrap()).unwrap(),
        target
    );
    assert!(super::program_target(&conflict, "computer_use.browser").is_err());
    assert_eq!(
        super::program_target(&[browser], load["tool_name"].as_str().unwrap()).unwrap(),
        target
    );
}

#[test]
fn readmission_search_input_matches_exact_name_without_newline_leak() {
    let input = super::readmission_search_input("web.run");
    let query = input["query"].as_str().expect("query string");
    assert_eq!(query, "^web\\.run$");
    assert!(!query.contains('\n'));
    assert!(!query.contains("\\n"));

    let mut target = tool("web.run");
    target.defer_loading = Some(true);
    let mut prefix_collision = tool("web.run_extended");
    prefix_collision.defer_loading = Some(true);
    let mut desc_collision = tool("other_tool");
    desc_collision.description = "wraps web.run internally".to_string();
    desc_collision.defer_loading = Some(true);

    let catalog = vec![prefix_collision, desc_collision, target];
    let mut active = initial_active_tools(&catalog);
    let mut cache = ToolActivationCache::default();
    let result = execute_tool_search_with_cache(
        codewhale_tools::names::TOOL_SEARCH_NAME,
        &input,
        &catalog,
        &mut active,
        &mut cache,
    )
    .expect("readmission search");
    assert_eq!(
        result.metadata.expect("metadata")["tool_references"],
        json!(["web.run"])
    );
}

#[test]
fn terminal_underscore_tools_are_visible_and_slash_aliases_are_not_registered() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let registry = crate::tools::registry::ToolRegistryBuilder::new()
        .with_terminal_tools()
        .build(crate::tools::spec::ToolContext::new(tmp.path()));
    let visible: BTreeSet<String> = registry
        .to_api_tools()
        .into_iter()
        .map(|tool| tool.name)
        .collect();
    let canonical = [
        "terminal_run",
        "terminal_send",
        "terminal_wait",
        "terminal_cancel",
        "terminal_reset",
    ];
    let legacy = [
        "terminal/run",
        "terminal/send",
        "terminal/wait",
        "terminal/cancel",
        "terminal/reset",
    ];
    for (new_name, old_name) in canonical.iter().zip(legacy.iter()) {
        assert!(
            visible.contains(*new_name),
            "{new_name} must be model-visible"
        );
        assert!(!registry.contains(old_name), "{old_name} is registered");
        assert!(tool_matches_any_rule(&[(*old_name).to_string()], new_name));
        assert!(tool_matches_any_rule(&[(*new_name).to_string()], old_name));
        assert!(tool_matches_any_rule(&["terminal/*".to_string()], new_name));
        assert!(tool_matches_any_rule(&["terminal_*".to_string()], old_name));
    }
}

#[test]
fn deferred_schema_hydration_returns_error_with_field_details() {
    let mut deferred = test_tool(
        "update_goal",
        json!({
            "type": "object",
            "properties": {
                "status": {
                    "type": "string",
                    "enum": ["complete", "blocked", "yield"],
                    "description": "Terminal or yield transition for the active goal."
                },
                "verification": {
                    "type": "object",
                    "description": "Structured proof for completion.",
                    "required": ["status"],
                    "properties": {
                        "status": {"type": "string", "enum": ["passed", "not_applicable"]},
                        "check": {"type": "string"}
                    }
                },
                "tags": {
                    "type": "array",
                    "description": "Optional labels.",
                    "items": {"type": "string"}
                }
            },
            "required": ["status"]
        }),
    );
    deferred.defer_loading = Some(true);

    let result = super::deferred_tool_schema_hydration_result(&deferred, &json!({}));
    assert!(!result.success);
    assert!(result.content.contains("status: string (complete | blocked | yield) required — Terminal or yield transition for the active goal."), "{}", result.content);
    assert!(result.content.contains("verification: object {check: string, status: string (passed | not_applicable) required} — Structured proof for completion."), "{}", result.content);
    assert!(
        result
            .content
            .contains("tags: array<string> — Optional labels."),
        "{}",
        result.content
    );
}

#[test]
fn goal_followup_tools_defer_by_default_and_auto_activate_together() {
    let mut catalog = vec![tool("create_goal"), tool("get_goal"), tool("update_goal")];
    apply_native_tool_deferral(&mut catalog, &HashSet::new());
    assert_eq!(catalog[0].defer_loading, Some(false));
    assert_eq!(catalog[1].defer_loading, Some(true));
    assert_eq!(catalog[2].defer_loading, Some(true));

    let mut active = initial_active_tools(&catalog);
    assert!(active.contains("create_goal"));
    assert!(!active.contains("get_goal"));
    assert!(!active.contains("update_goal"));

    let mut cache = ToolActivationCache::default();
    let changed =
        super::activate_goal_followup_tools(&catalog, &mut active, &mut cache, &mut |names| {
            ToolActivationCache::test_measure(&catalog, names)
        })
        .expect("goal followup activation");
    assert!(changed);
    assert!(active.contains("get_goal"));
    assert!(active.contains("update_goal"));

    let changed_again =
        super::activate_goal_followup_tools(&catalog, &mut active, &mut cache, &mut |_| {
            panic!("already-active goal tools must not re-measure")
        })
        .expect("idempotent activation");
    assert!(!changed_again);
}

#[test]
fn activate_result_dependencies_skips_when_already_active_or_eager() {
    let mut retrieval = tool("retrieve_tool_result");
    retrieval.defer_loading = Some(true);
    let catalog = vec![retrieval];
    let mut active = initial_active_tools(&catalog);
    active.remove("retrieve_tool_result");
    let mut cache = ToolActivationCache::default();
    let spilled = crate::tools::spec::ToolResult::success("preview")
        .with_metadata(json!({"evidence_available": true}));

    let first = super::activate_result_dependencies(
        &catalog,
        &mut active,
        &mut cache,
        &spilled,
        &mut |names| ToolActivationCache::test_measure(&catalog, names),
    )
    .expect("first spill activates retrieval");
    assert!(first);
    assert!(active.contains("retrieve_tool_result"));

    let second = super::activate_result_dependencies(
        &catalog,
        &mut active,
        &mut cache,
        &spilled,
        &mut |_| panic!("second spill must not re-measure or re-activate"),
    )
    .expect("second spill is a no-op");
    assert!(!second);
}

#[test]
fn task_shell_wait_is_eager_by_default_and_auto_activates_when_compact_defers_it() {
    let mut standard = vec![tool("bash"), tool("task_shell_wait")];
    apply_native_tool_deferral(&mut standard, &HashSet::new());
    assert_eq!(standard[0].defer_loading, Some(false));
    assert_eq!(standard[1].defer_loading, Some(false));

    let mut catalog = vec![tool("bash"), tool("task_shell_wait")];
    apply_native_tool_deferral(&mut catalog, &HashSet::new());
    super::apply_tool_surface_budget(
        &mut catalog,
        crate::model_profile::ToolSurfaceBudget::Compact,
        &HashSet::new(),
    );
    assert_eq!(catalog[0].defer_loading, Some(false));
    assert_eq!(catalog[1].defer_loading, Some(true));

    let mut active = initial_active_tools(&catalog);
    assert!(active.contains("bash"));
    assert!(!active.contains("task_shell_wait"));

    let mut cache = ToolActivationCache::default();
    let background_bash = crate::tools::spec::ToolResult::success("Background task started")
        .with_metadata(json!({"status": "Running", "backgrounded": true, "task_id": "shell_1"}));
    let activated = super::activate_result_dependencies(
        &catalog,
        &mut active,
        &mut cache,
        &background_bash,
        &mut |names| ToolActivationCache::test_measure(&catalog, names),
    )
    .expect("background bash activates task_shell_wait");
    assert!(activated);
    assert!(active.contains("task_shell_wait"));

    let repeated =
        super::activate_background_shell_tools(&catalog, &mut active, &mut cache, &mut |_| {
            panic!("already-active task_shell_wait must not re-measure")
        })
        .expect("idempotent activation");
    assert!(!repeated);

    let mut active_exec = initial_active_tools(&catalog);
    let mut cache_exec = ToolActivationCache::default();
    let exec_running = crate::tools::spec::ToolResult::success("Background task started")
        .with_metadata(json!({"status": "Running", "task_id": "shell_2"}));
    let activated_exec = super::activate_result_dependencies(
        &catalog,
        &mut active_exec,
        &mut cache_exec,
        &exec_running,
        &mut |names| ToolActivationCache::test_measure(&catalog, names),
    )
    .expect("exec_shell running task activates task_shell_wait");
    assert!(activated_exec);
    assert!(active_exec.contains("task_shell_wait"));
}

#[test]
fn named_tool_allowlist_keeps_retrieval_deferred_unless_listed() {
    let catalog = build_model_tool_catalog_with_surface(
        ["read", "bash", "task_shell_wait", "retrieve_tool_result"]
            .into_iter()
            .map(tool)
            .collect(),
        Vec::new(),
        AppMode::Agent,
        &HashSet::new(),
        crate::model_profile::ToolSurfaceBudget::Standard,
    );
    let policy = super::ToolSurfacePolicy::new(
        crate::tools::ToolRegistry::new(crate::tools::ToolContext::for_empty_registry()),
        Some(catalog.clone()),
        AppMode::Agent,
        &HashSet::new(),
        false,
        Some(vec!["read".to_string()]),
        None,
        None,
        ToolMode::Direct,
    );
    let active = policy.active.expect("tools field");
    assert_eq!(
        active
            .iter()
            .map(|tool| tool.name.as_str())
            .collect::<Vec<_>>(),
        ["read"]
    );
    assert!(
        policy
            .catalog
            .iter()
            .any(|tool| tool.name == "retrieve_tool_result" && tool.defer_loading == Some(true))
    );

    let named = super::ToolSurfacePolicy::new(
        crate::tools::ToolRegistry::new(crate::tools::ToolContext::for_empty_registry()),
        Some(catalog),
        AppMode::Agent,
        &HashSet::new(),
        false,
        Some(vec!["read".to_string(), "retrieve_tool_result".to_string()]),
        None,
        None,
        ToolMode::Direct,
    );
    assert!(
        named
            .active
            .expect("tools field")
            .iter()
            .any(|tool| tool.name == "retrieve_tool_result")
    );
}

#[test]
fn named_turn_ignores_global_and_cached_retrieval_until_evidence_is_offered() {
    let retrieval = "retrieve_tool_result";
    let always_load = HashSet::from([retrieval.to_owned(), "task_shell_wait".to_owned()]);
    let policy = |allowed: &str, denied: Option<Vec<String>>| {
        let catalog = build_model_tool_catalog_with_surface(
            ["read", "task_shell_wait", retrieval]
                .into_iter()
                .map(tool)
                .collect(),
            Vec::new(),
            AppMode::Agent,
            &always_load,
            crate::model_profile::ToolSurfaceBudget::Standard,
        );
        super::ToolSurfacePolicy::new(
            crate::tools::ToolRegistry::new(crate::tools::ToolContext::for_empty_registry()),
            Some(catalog),
            AppMode::Agent,
            &always_load,
            false,
            Some(vec![allowed.to_owned()]),
            denied,
            None,
            ToolMode::Direct,
        )
    };
    let read = policy("read", None);
    let mut cache = ToolActivationCache::default();
    let mut active = read.active_names.clone();
    assert_eq!(active, HashSet::from(["read".to_owned()]));
    let saved = crate::tools::spec::ToolResult::success("preview")
        .with_metadata(json!({"evidence_available": true}));
    assert!(
        super::activate_result_dependencies(
            &read.catalog,
            &mut active,
            &mut cache,
            &saved,
            &mut |names| ToolActivationCache::test_measure(&read.catalog, names),
        )
        .expect("activate the saved result reader")
    );
    assert!(active.contains(retrieval));
    assert!(cache.names().any(|name| name == retrieval));

    let next = policy("read", None);
    let mut active = next.active_names.clone();
    next.restore_cached_names(&mut active, &cache);
    assert_eq!(active, HashSet::from(["read".to_owned()]));
    assert!(policy("unknown_tool", None).active.is_none());
    assert!(policy(retrieval, None).active_names.contains(retrieval));
    let denied = policy("read", Some(vec![retrieval.to_owned()]));
    assert!(!denied.allows_tool(retrieval));
    assert!(!denied.catalog.iter().any(|tool| tool.name == retrieval));
}

#[test]
fn standard_surface_keeps_the_tool_list_after_background_shell_and_shortened_result() {
    let mut catalog = vec![
        tool("bash"),
        tool("task_shell_wait"),
        tool("retrieve_tool_result"),
    ];
    apply_native_tool_deferral(&mut catalog, &HashSet::new());
    let mut active = initial_active_tools(&catalog);
    let before =
        serde_json::to_string(&super::active_tools_for_step(&catalog, &active)).expect("prefix");
    let mut cache = ToolActivationCache::default();
    let background = crate::tools::spec::ToolResult::success("Background task started")
        .with_metadata(json!({"status": "Running", "backgrounded": true, "task_id": "shell_1"}));
    assert!(
        !super::activate_result_dependencies(
            &catalog,
            &mut active,
            &mut cache,
            &background,
            &mut |_| panic!("eager task_shell_wait must not be measured or added"),
        )
        .expect("background shell is a no-op")
    );
    let shortened = crate::tools::spec::ToolResult::success("preview")
        .with_metadata(json!({"evidence_available": true}));
    assert!(
        !super::activate_result_dependencies(
            &catalog,
            &mut active,
            &mut cache,
            &shortened,
            &mut |_| panic!("eager retrieve_tool_result must not be measured or added"),
        )
        .expect("shortened result is a no-op")
    );
    assert_eq!(
        serde_json::to_string(&super::active_tools_for_step(&catalog, &active)).expect("prefix"),
        before
    );
}

#[test]
fn deferred_tool_baseline_is_measured_once_per_route_and_catalog() {
    struct CountingMeasureClient {
        calls: std::sync::atomic::AtomicUsize,
        baseline_calls: std::sync::atomic::AtomicUsize,
    }
    #[async_trait::async_trait]
    impl crate::core::model_client::ModelClient for CountingMeasureClient {
        fn provider_name(&self) -> &str {
            "count-measure-7912"
        }
        fn model(&self) -> &str {
            "count-measure-model-7912"
        }
        fn measure_outbound_tools(
            &self,
            request: codewhale_models::MessageRequest,
        ) -> anyhow::Result<Option<crate::llm_client::ToolWireMeasurement>> {
            self.calls.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
            let count = request.tools.as_ref().map_or(0, Vec::len);
            if count == 1 {
                self.baseline_calls
                    .fetch_add(1, std::sync::atomic::Ordering::SeqCst);
            }
            Ok(Some(crate::llm_client::ToolWireMeasurement {
                tool_schema_bytes: count * 100,
                tool_schema_sha256: format!("{count}"),
                tool_count: count,
                omitted_tool_names: Vec::new(),
                omitted_tool_count: 0,
            }))
        }
        async fn create_message(
            &self,
            _request: codewhale_models::MessageRequest,
        ) -> anyhow::Result<codewhale_models::MessageResponse> {
            anyhow::bail!("measurement only")
        }
        async fn create_message_stream(
            &self,
            _request: codewhale_models::MessageRequest,
        ) -> anyhow::Result<crate::llm_client::StreamEventBox> {
            anyhow::bail!("measurement only")
        }
        async fn health_check(&self) -> anyhow::Result<bool> {
            Ok(true)
        }
    }
    let client = CountingMeasureClient {
        calls: std::sync::atomic::AtomicUsize::new(0),
        baseline_calls: std::sync::atomic::AtomicUsize::new(0),
    };
    let mut deferred = tool("deferred_tool");
    deferred.defer_loading = Some(true);
    let catalog = vec![tool("read"), deferred];
    let names = vec!["deferred_tool".to_string()];
    let first = super::measure_deferred_tools(
        &client,
        "count-measure-model-7912",
        None,
        false,
        &catalog,
        &names,
    )
    .expect("first measurement");
    let second = super::measure_deferred_tools(
        &client,
        "count-measure-model-7912",
        None,
        false,
        &catalog,
        &names,
    )
    .expect("second measurement");
    assert_eq!(first.schema_bytes, Some(100));
    assert_eq!(second.schema_bytes, Some(100));
    assert_eq!(
        client
            .baseline_calls
            .load(std::sync::atomic::Ordering::SeqCst),
        1
    );
    assert_eq!(client.calls.load(std::sync::atomic::Ordering::SeqCst), 3);
}

#[test]
fn bm25_tool_search_expands_curated_synonyms_without_false_substring_hits() {
    let mut catalog = [
        "read_media",
        "Git",
        "Run",
        "terminal_run",
        "task_shell_wait",
        "agent",
        "workflow",
        "remember",
        "Web",
        "lsp",
        "todo_write",
        "tasks",
        "thread_status",
        "session_search",
        "prune_cache",
    ]
    .into_iter()
    .map(|name| {
        let mut entry = tool(name);
        entry.description = format!("Tool {name}");
        entry.defer_loading = Some(true);
        entry
    })
    .collect::<Vec<_>>();
    catalog.push({
        let mut entry = tool("mcp_git_status");
        entry.description = "MCP repo status".to_string();
        entry.defer_loading = Some(true);
        entry
    });

    let active = HashSet::new();
    let cases = [
        ("screenshot", "read_media"),
        ("pdf", "read_media"),
        ("image", "read_media"),
        ("branch", "Git"),
        ("diff", "Git"),
        ("commit", "Git"),
        ("lint", "Run"),
        ("build", "Run"),
        ("check", "Run"),
        ("pty", "terminal_run"),
        ("bg", "task_shell_wait"),
        ("background", "task_shell_wait"),
        ("subagent", "agent"),
        ("delegate", "agent"),
        ("worker", "agent"),
        ("spawn", "agent"),
        ("memory", "remember"),
        ("note", "remember"),
        ("http", "Web"),
        ("url", "Web"),
        ("definition", "lsp"),
        ("defined", "lsp"),
        ("yesterday", "session_search"),
        ("references", "lsp"),
        ("diagnostics", "lsp"),
        ("checklist", "todo_write"),
        ("plan", "todo_write"),
    ];
    for (query, expected) in cases {
        let matches = super::discover_tools_with_bm25_like(&catalog, query, 8, &active, None);
        assert!(
            matches.iter().any(|name| name == expected),
            "query {query:?} should find {expected:?}, got {matches:?}"
        );
    }

    let pdf_matches = super::discover_tools_with_bm25_like(&catalog, "pdf", 8, &active, None);
    assert!(
        !pdf_matches.iter().any(|name| name == "thread_status"),
        "synonym expansion must not match substrings inside words: {pdf_matches:?}"
    );
    let lint_matches = super::discover_tools_with_bm25_like(&catalog, "lint", 8, &active, None);
    assert!(
        !lint_matches.iter().any(|name| name == "prune_cache"),
        "synonym expansion must not match substrings inside words: {lint_matches:?}"
    );
    let exact_git = super::discover_tools_with_bm25_like(&catalog, "git", 8, &active, None);
    assert_eq!(exact_git.first().map(String::as_str), Some("Git"));
}

#[test]
fn deferred_named_batch_keeps_execute_tools_schema_minimal() {
    let step_schema = json!({"type": "object", "properties": {
        "target": {"type": "string", "description": "x".repeat(400)},
        "find": {"type": "object", "properties": {"query": {"type": "string"}}}
    }});
    let mut batch = tool("mcp_cu_run_actions");
    batch.description = "Run several computer-use steps.".repeat(20);
    batch.defer_loading = Some(true);
    batch.input_schema = json!({
        "type": "object",
        "required": ["steps"],
        "properties": {"steps": {
            "type": "array", "minItems": 1, "maxItems": 8,
            "items": {"type": "object", "required": ["tool"], "properties": {
                "tool": {"type": "string", "enum": ["click", "drag"]},
                "arguments": {"type": "object", "oneOf": [step_schema.clone(), step_schema]}
            }}
        }}
    });
    let mut catalog = vec![
        crate::tools::codemode::execute_tools_tool_definition(),
        batch,
    ];
    let members = vec!["click".to_string(), "drag".to_string()];
    assert!(super::configure_composition_entry(
        &mut catalog,
        Some("mcp_cu_run_actions"),
        &members
    ));
    let offered = &catalog[0].input_schema["properties"]["batch"];
    let rendered = offered.to_string();
    assert!(!rendered.contains("xxxxxxxx"), "{rendered}");
    assert!(!rendered.contains("computer-use steps"), "{rendered}");
    assert!(rendered.contains("tools.describe"), "{rendered}");
    assert!(super::offered_batch_allows(
        &catalog,
        "mcp_cu_run_actions",
        &json!({"steps": [{"tool": "click", "arguments": {}}]})
    ));

    let target = "mcp_plugin-12-computer-use-computer_run_actions";
    catalog[1].name = target.into();
    assert!(super::configure_composition_entry(
        &mut catalog,
        Some(target),
        &members
    ));
    let schema = super::offered_batch(&catalog).unwrap();
    assert_eq!(schema["tool"]["enum"][0], "computer_use.run_actions");
    assert!(!schema.to_string().contains("plugin-12"));
    let steps = json!({"steps":[{"tool":"click","arguments":{}}]});
    assert!(super::offered_batch_allows(&catalog, target, &steps));
    assert!(!super::offered_batch_allows(
        &catalog,
        "computer_use.run_actions",
        &steps
    ));
    assert!(!super::offered_batch_allows(
        &catalog,
        "mcp_other_run_actions",
        &steps
    ));
    assert_eq!(super::unique_named_batch(&catalog), Some(1));
    catalog.push(tool("mcp_computer_use_run_actions"));
    assert_eq!(super::unique_named_batch(&catalog), None);
    assert!(!super::offered_batch_allows(&catalog, target, &steps));
    assert!(super::configure_composition_entry(
        &mut catalog,
        Some(target),
        &members
    ));
    assert!(super::offered_batch(&catalog).is_none());
}

#[test]
fn tool_search_ranks_first_party_names_above_mcp_description_hits() {
    let mut run = tool("Run");
    run.defer_loading = Some(true);
    let mut git = tool("Git");
    git.defer_loading = Some(true);
    let mut computer = tool("mcp_cu_run_actions");
    computer.description = "Run tests, run actions, run anything on the desktop.".to_string();
    computer.defer_loading = Some(true);
    let mut notebook = tool("mcp_db_run_notebook");
    notebook.description = "Run a notebook".to_string();
    notebook.defer_loading = Some(true);
    let catalog = vec![computer, notebook, run, git];
    let found = super::discover_tools_with_bm25_like(
        &catalog,
        "run tests cargo",
        super::TOOL_SEARCH_DEFAULT_MAX_RESULTS,
        &HashSet::new(),
        None,
    );
    assert_eq!(found.first().map(String::as_str), Some("Run"), "{found:?}");
    assert!(!found.iter().any(|name| name == "Git"), "{found:?}");
    assert!(found.len() <= 4, "{found:?}");
}

#[test]
fn program_discovery_resolves_one_name_and_reports_cuts_and_gaps() {
    let catalog: Vec<Tool> = [
        "agent",
        "dup_run",
        "execute_tools",
        "list_dir",
        "mcp_GitHub_list_issues",
        "mcp_dup_run",
        "todo_write",
        "tool_search",
    ]
    .into_iter()
    .map(tool)
    .collect();
    let discover = |input: serde_json::Value| {
        super::describe_tools_for_program(&input, &catalog).map(|result| {
            serde_json::from_str::<serde_json::Value>(&result.content).expect("discovery JSON")
        })
    };
    let resolve = |namespace: &str, op: &str| {
        discover(json!({"mode": "resolve", "namespace": namespace, "op": op}))
    };
    assert_eq!(resolve("todo", "write").unwrap()["name"], "todo_write");
    assert_eq!(
        resolve("github", "listIssues").unwrap()["name"],
        "mcp_GitHub_list_issues"
    );
    assert!(resolve("tool", "search").is_err());
    let unknown = resolve("todo", "wrte").unwrap_err().to_string();
    assert!(unknown.contains("todo_write("), "{unknown}");
    let ambiguous = resolve("dup", "run").unwrap_err().to_string();
    assert!(
        ambiguous.contains("mcp_dup_run(") && ambiguous.contains("more than one"),
        "{ambiguous}"
    );

    let cut = discover(json!({"mode":"search","query":"dup_run","max_results":1})).unwrap();
    assert_eq!(cut["total"], 2);
    assert_eq!(cut["truncated"], true);
    assert_eq!(cut["tools"].as_array().unwrap().len(), 1);
    assert!(
        cut["tools"][0]["signature"]
            .as_str()
            .unwrap()
            .contains("args:")
    );
    let listed = discover(json!({"mode": "list", "max_results": 3})).unwrap();
    assert_eq!(listed["total"], 6);
    assert_eq!(listed["truncated"], true);
    assert_eq!(listed["tools"][0]["direct_only"], true, "{listed}");
    assert!(listed["tools"][0].get("signature").is_none(), "{listed}");
    assert!(listed["tools"][1]["namespace"].is_null(), "{listed}");
    assert!(listed["tools"][2]["namespace"].is_null(), "{listed}");
    let github = discover(json!({"mode": "list", "namespace": "github"})).unwrap();
    assert_eq!(github["tools"][0]["namespace"], "GitHub");

    for namespace in ["tool", "execute"] {
        let found =
            discover(json!({"mode": "search", "query": "", "namespace": namespace})).unwrap();
        assert_eq!(found["tools"], json!([]), "{namespace}");
    }

    let described =
        discover(json!({"mode": "describe", "names": ["nope", "list_dir", "list_dir"]})).unwrap();
    assert_eq!(described["tools"][0]["missing"], true, "{described}");
    assert_eq!(described["tools"][1]["name"], "list_dir");
    assert!(
        described["tools"][1]["signature"]
            .as_str()
            .is_some_and(|sig| sig.contains("list_dir(")),
        "{described}"
    );
    assert_eq!(described["tools"][2]["name"], "list_dir");
}

#[test]
fn codemode_suggestions_suppress_unrelated_filler_matches_and_keep_real_typos() {
    let catalog: Vec<Tool> = [
        "retrieve_tool_result",
        "notify",
        "mcp_linear_get_release_note",
        "mcp_linear_list_issues",
        "read_file",
        "grep_files",
    ]
    .into_iter()
    .map(tool)
    .collect();

    assert_eq!(
        super::suggest_tools_for_codemode(&catalog, "definitely_not_a_tool", 3),
        Vec::<String>::new()
    );
    assert_eq!(
        super::suggest_tools_for_codemode(&catalog, "get_tool", 3),
        Vec::<String>::new()
    );
    assert_eq!(
        super::suggest_tools_for_codemode(&catalog, "xyzzy_nonexistent", 3),
        Vec::<String>::new()
    );
    assert_eq!(
        super::suggest_tools_for_codemode(&catalog, "read_fil", 3),
        vec!["read_file".to_string()]
    );
    assert_eq!(
        super::suggest_tools_for_codemode(&catalog, "linear_issue", 3),
        vec!["mcp_linear_list_issues".to_string()]
    );
    assert_eq!(
        super::suggest_tools_for_codemode(&catalog, "grep_file", 3),
        vec!["grep_files".to_string()]
    );
}

#[test]
fn discovery_uses_live_examples_without_changing_the_pinned_head() {
    use crate::tools::{
        ToolContext, ToolRegistry, automation::AutomationTool, github::GithubTool,
        terminal_session::TerminalRunTool, web_tool::WebTool,
    };
    use std::sync::Arc;

    let dir = tempfile::tempdir().unwrap();
    let mut context = ToolContext::new(dir.path());
    context
        .features
        .enable(codewhale_runtime::features::Feature::ShellTool);
    let mut registry = ToolRegistry::new(context);
    registry.register(Arc::new(WebTool::new("Web")));
    registry.register(Arc::new(GithubTool::new("github")));
    registry.register(Arc::new(AutomationTool::new("automation")));
    registry.register(Arc::new(TerminalRunTool));
    let mut catalog = registry.to_api_tools_with_cache(true);
    apply_native_tool_deferral(&mut catalog, &HashSet::new());
    catalog.push(super::tool_search_tool());
    let initial = initial_active_tools(&catalog);
    let head = super::active_tools_for_step(&catalog, &initial);
    let before = serde_json::to_vec(&head).unwrap();
    assert_eq!(head.len(), 1);
    for (query, name) in [
        ("search the web", "Web"),
        ("github issue", "github"),
        ("schedule automation", "automation"),
        ("terminal", "terminal_run"),
    ] {
        let mut cache = ToolActivationCache::default();
        let mut active = initial.clone();
        let result = super::execute_tool_search_measured_for_mode(
            Some(&registry),
            &json!({"query": query}),
            &catalog,
            AppMode::Agent,
            &mut active,
            &mut cache,
            &mut |names| ToolActivationCache::test_measure(&catalog, names),
        )
        .unwrap();
        let content: serde_json::Value = serde_json::from_str(&result.content).unwrap();
        let detail = content["details"]
            .as_array()
            .unwrap()
            .iter()
            .find(|d| d["name"] == name)
            .unwrap_or_else(|| panic!("{query}: {content}"));
        let definition = catalog.iter().find(|tool| tool.name == name).unwrap();
        assert!(super::deferred_first_call_matches_schema(
            definition,
            &detail["example"]
        ));
        assert!(detail["estimated_schema_tokens"].as_u64().unwrap() > 0);
        assert_eq!(detail["surface"], "Work catalog");
        assert!(detail["purpose"].is_string());
        assert!(detail["capabilities"].is_array());
        let spec = registry.get(name).unwrap();
        assert_eq!(
            detail["example_approval"],
            format!("{:?}", spec.approval_requirement_for(&detail["example"]))
        );
        if name == "automation" {
            assert_eq!(detail["default_approval"], "Required");
            assert_eq!(detail["example_approval"], "Auto");
        }
        let after = super::active_tools_for_step(&catalog, &active);
        assert_eq!(before, serde_json::to_vec(&after[..head.len()]).unwrap());
        assert!(after.iter().any(|entry| entry.name == name));
    }
}

#[test]
fn discovery_explains_missing_tools_and_respects_the_mode_and_child_surface() {
    use crate::tools::{ToolContext, ToolRegistry};
    let mut catalog = vec![tool("read"), tool("terminal_run")];
    catalog[1].defer_loading = Some(true);
    let mut active = initial_active_tools(&catalog);
    let mut cache = ToolActivationCache::default();
    for (query, reason) in [
        ("terminal", "Plan"),
        ("mcp_missing", "/mcp"),
        ("scratch", "scratch path"),
    ] {
        let result = super::execute_tool_search_measured_for_mode(
            None,
            &json!({"query":query}),
            &catalog,
            AppMode::Plan,
            &mut active,
            &mut cache,
            &mut |names| ToolActivationCache::test_measure(&catalog, names),
        )
        .unwrap();
        let content: serde_json::Value = serde_json::from_str(&result.content).unwrap();
        assert_eq!(content["tool_references"], json!([]));
        assert!(
            content["note"].as_str().unwrap().contains(reason),
            "{content}"
        );
        assert_eq!(cache.names().count(), 0);
        assert!(!active.contains("terminal_run"));
    }
    let dir = tempfile::tempdir().unwrap();
    let mut context = ToolContext::new(dir.path());
    context.tool_authority = Some(std::sync::Arc::new(
        serde_json::from_value(json!({
            "schema_version":1,"owner":"scout","authority":"read_only"
        }))
        .unwrap(),
    ));
    let registry = ToolRegistry::new(context);
    let result = super::describe_tools_in_session(
        &json!({"mode":"search","query":"read"}),
        &catalog[..1],
        Some(&registry),
        Some(AppMode::Agent),
    )
    .unwrap();
    let content: serde_json::Value = serde_json::from_str(&result.content).unwrap();
    assert_eq!(
        content["tools"][0]["details"]["surface"],
        "Read-only worker catalog"
    );
    assert!(!result.content.contains("terminal_run"));
    let mut mcp = tool("mcp_public_read");
    mcp.input_schema = json!({"type":"object","properties":{"path":{"type":"string","default":"private value"}},"required":["path"]});
    let result = super::describe_tools_for_program(
        &json!({"mode":"search","query":"mcp_public_read"}),
        &[mcp],
    )
    .unwrap();
    assert!(result.content.contains("untrusted"));
    assert!(!result.content.contains("private value"));
}

fn policy_for(
    tools: Vec<Tool>,
    allowed: Option<Vec<String>>,
    denied: Option<Vec<String>>,
    tool_mode: ToolMode,
) -> super::ToolSurfacePolicy {
    let always_load = HashSet::new();
    let catalog = build_model_tool_catalog_with_surface(
        tools,
        Vec::new(),
        AppMode::Agent,
        &always_load,
        crate::model_profile::ToolSurfaceBudget::Standard,
    );
    super::ToolSurfacePolicy::new(
        crate::tools::ToolRegistry::new(crate::tools::ToolContext::for_empty_registry()),
        Some(catalog),
        AppMode::Agent,
        &always_load,
        false,
        allowed,
        denied,
        None,
        tool_mode,
    )
}

fn active_names(policy: &super::ToolSurfacePolicy) -> Vec<String> {
    policy
        .active
        .as_ref()
        .map(|tools| tools.iter().map(|tool| tool.name.clone()).collect())
        .unwrap_or_default()
}

#[test]
fn every_discovery_surface_keeps_a_callable_internal_entry_point() {
    let mut deferred = tool("deferred_report");
    deferred.defer_loading = Some(true);
    let tools = || {
        vec![
            tool("read"),
            tool("write"),
            tool("bash"),
            tool("agent"),
            deferred.clone(),
        ]
    };

    let direct = policy_for(tools(), None, None, ToolMode::Direct);
    let direct_active = active_names(&direct);
    assert!(direct_active.iter().any(|name| name == "tool_search"));
    assert!(!direct_active.iter().any(|name| name == "execute_tools"));
    assert!(
        direct
            .catalog
            .iter()
            .any(|entry| entry.name == "execute_tools" && entry.defer_loading == Some(true))
    );
    assert!(
        direct
            .catalog
            .iter()
            .any(|entry| entry.name == "deferred_report")
    );

    let code = policy_for(tools(), None, None, ToolMode::CodeMode);
    let code_active = active_names(&code);
    assert!(code_active.iter().any(|name| name == "execute_tools"));
    assert!(!code.catalog.iter().any(|entry| entry.name == "tool_search"));
    assert!(
        code.catalog
            .iter()
            .any(|entry| entry.name == "deferred_report")
    );
}

#[test]
fn allowed_tools_keep_their_discovery_entry_point_and_denied_tools_stay_inaccessible() {
    let tools = || {
        vec![
            tool("read"),
            tool("bash"),
            tool("deferred_report"),
            tool("denied_report"),
        ]
    };

    let execute_only = policy_for(
        tools(),
        Some(vec!["execute_tools".to_string()]),
        None,
        ToolMode::Direct,
    );
    assert_eq!(
        active_names(&execute_only),
        vec!["execute_tools".to_string()]
    );
    assert!(
        execute_only
            .catalog
            .iter()
            .all(|entry| entry.name != "tool_search")
    );

    let search_only = policy_for(
        tools(),
        Some(vec!["tool_search".to_string()]),
        None,
        ToolMode::Direct,
    );
    assert_eq!(active_names(&search_only), vec!["tool_search".to_string()]);
    assert!(
        search_only
            .catalog
            .iter()
            .all(|entry| entry.name != "execute_tools")
    );

    let read_only = policy_for(
        tools(),
        Some(vec!["read".to_string()]),
        None,
        ToolMode::Direct,
    );
    assert_eq!(active_names(&read_only), vec!["read".to_string()]);

    let no_tools = policy_for(tools(), Some(Vec::new()), None, ToolMode::Direct);
    assert!(no_tools.active.is_none(), "--no-tools sends no tools field");
    assert!(no_tools.catalog.is_empty());

    let denied = policy_for(
        tools(),
        None,
        Some(vec!["denied_report".to_string()]),
        ToolMode::Direct,
    );
    assert!(
        denied
            .catalog
            .iter()
            .all(|entry| entry.name != "denied_report"),
        "a denied tool must leave the catalog and discovery index"
    );
    assert!(
        active_names(&denied)
            .iter()
            .any(|name| name == "tool_search")
    );
}

#[test]
fn permitted_deferred_tool_is_discovered_activated_and_returned_for_next_step() {
    let mut report = tool("deferred_report");
    report.description = "Summarize deferred quarterly reports".to_string();
    report.defer_loading = Some(true);
    let denied = tool("denied_report");
    let policy = policy_for(
        vec![tool("read"), report, denied],
        None,
        Some(vec!["denied_report".to_string()]),
        ToolMode::Direct,
    );
    let catalog = policy.catalog.clone();
    let mut active: HashSet<String> = active_names(&policy).into_iter().collect();
    let mut cache = ToolActivationCache::default();
    let result = execute_tool_search_with_cache(
        codewhale_tools::names::TOOL_SEARCH_NAME,
        &json!({"query": "deferred quarterly report", "match": "bm25"}),
        &catalog,
        &mut active,
        &mut cache,
    )
    .expect("permitted deferred tool is discoverable");
    let references = result.metadata.expect("search metadata")["tool_references"].clone();
    assert_eq!(references, json!(["deferred_report"]));
    let next = super::active_tools_for_request(&catalog, &active, false).expect("next tools");
    assert!(next.iter().any(|entry| entry.name == "deferred_report"));
    assert!(next.iter().all(|entry| entry.name != "denied_report"));
}

#[test]
fn compact_surface_compacts_oversized_schema_detail_and_keeps_discovery_paths() {
    let mut agent = tool("agent");
    agent.description = "A detailed delegation tool. ".repeat(120);
    agent.input_schema = json!({
        "type": "object",
        "properties": {
            "action": {
                "type": "string",
                "enum": ["start", "status", "cancel"],
                "description": "Very long action guidance. ".repeat(120)
            },
            "prompt": {
                "type": "string",
                "description": "Long prompt guidance. ".repeat(120)
            }
        },
        "required": ["action"]
    });
    let before = serde_json::to_string(&agent).unwrap().len();
    let catalog = build_model_tool_catalog_with_surface(
        vec![tool("read"), agent, tool("deferred_report")],
        Vec::new(),
        AppMode::Agent,
        &HashSet::new(),
        crate::model_profile::ToolSurfaceBudget::Compact,
    );
    let compacted = catalog.iter().find(|entry| entry.name == "agent").unwrap();
    let after = serde_json::to_string(compacted).unwrap().len();
    assert!(after < before / 2, "before={before}, after={after}");
    assert_eq!(compacted.input_schema["required"], json!(["action"]));
    assert_eq!(
        compacted.input_schema["properties"]["action"]["enum"],
        json!(["start", "status", "cancel"])
    );

    let policy = super::ToolSurfacePolicy::new(
        crate::tools::ToolRegistry::new(crate::tools::ToolContext::for_empty_registry()),
        Some(catalog.clone()),
        AppMode::Agent,
        &HashSet::new(),
        false,
        None,
        None,
        None,
        ToolMode::Direct,
    );
    assert!(
        active_names(&policy)
            .iter()
            .any(|name| name == "tool_search")
    );
    assert!(
        policy
            .catalog
            .iter()
            .any(|entry| entry.name == "deferred_report")
    );

    let mut code_catalog = vec![
        crate::tools::codemode::execute_tools_tool_definition(),
        tool("deferred_report"),
    ];
    super::ensure_advanced_tooling(
        &mut code_catalog,
        AppMode::Agent,
        &HashSet::new(),
        ToolMode::CodeMode,
    );
    super::settle_discovery_surface(&mut code_catalog, false, false);
    assert!(
        code_catalog
            .iter()
            .any(|entry| entry.name == "execute_tools")
    );
    assert!(code_catalog.iter().all(|entry| entry.name != "tool_search"));
}

#[test]
fn computer_use_program_discovery_names_the_product_and_resolves_only_live_routes() {
    let request = "mcp_plugin-12-computer-use-computer_request_access";
    let mut script = tool("mcp_plugin-12-computer-use-computer_app_script");
    script.description = "Run a script in the target application.".into();
    let mut access = tool(request);
    access.description = "Probe permissions and capabilities of a computer.".into();
    let catalog = vec![script, access, tool("mcp_other_request_access")];
    let discover = |input: serde_json::Value| {
        let result = super::describe_tools_for_program(&input, &catalog).unwrap();
        serde_json::from_str::<serde_json::Value>(&result.content).unwrap()
    };
    for query in ["CU", "Computer Use", "computer-use"] {
        let result = discover(json!({"mode":"search","query":query}));
        assert_eq!(result["total"], 2);
        assert_eq!(result["tools"][0]["name"], "computer_use.request_access");
        assert_eq!(result["tools"][0]["namespace"], "computer_use");
        assert!(!result.to_string().contains("plugin-12"), "{result}");
    }
    let listed = discover(json!({"mode":"list","namespace":"computer_use"}));
    assert_eq!(listed["total"], 2);
    let described = discover(json!({"mode":"describe","names":["computer_use.request_access"]}));
    assert_eq!(described["tools"][0]["name"], "computer_use.request_access");
    let resolve = json!({"mode":"resolve","namespace":"computer_use","op":"request_access"});
    assert_eq!(discover(resolve.clone())["name"], request);
    assert!(super::describe_tools_for_program(&resolve, &[]).is_err());
    let manual = tool("mcp_computer_use_request_access");
    assert!(super::describe_tools_for_program(&resolve, std::slice::from_ref(&manual)).is_err());
    assert!(super::describe_tools_for_program(&resolve, &[manual, tool(request)]).is_err());
}

#[test]
fn computer_use_discovery_respects_manual_servers_and_ambiguous_shortcuts() {
    let request = "mcp_plugin-12-computer-use-computer_request_access";
    let catalog = vec![
        tool("mcp_cu_read"),
        tool("mcp_computer-use_find"),
        tool("mcp_computer_use_request_access"),
        tool(request),
    ];
    let discover = |input: serde_json::Value| {
        let result = super::describe_tools_for_program(&input, &catalog).unwrap();
        serde_json::from_str::<serde_json::Value>(&result.content).unwrap()
    };
    for (ns, op) in [("cu", "read"), ("computer-use", "find")] {
        let expected = format!("mcp_{ns}_{op}");
        let listed = discover(json!({"mode":"list","namespace":ns}));
        assert_eq!(listed["total"], 1);
        assert_eq!(listed["tools"][0]["name"], expected);
        let resolved = discover(json!({"mode":"resolve","namespace":ns,"op":op}));
        assert_eq!(resolved["name"], expected);
    }
    for input in [
        json!({"mode":"search","query":"CU"}),
        json!({"mode":"list","namespace":"computer_use"}),
        json!({"mode":"describe","names":[request]}),
    ] {
        let result = discover(input);
        assert_eq!(result["tools"][0]["name"], request);
        assert!(!result.to_string().contains("computer_use.request_access"));
    }
}
