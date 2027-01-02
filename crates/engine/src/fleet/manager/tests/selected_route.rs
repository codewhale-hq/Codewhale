use super::*;
use crate::fleet::members::{add_fleet_model, remove_fleet_model};
use codewhale_config::catalog::{
    CatalogOffering, ProviderCatalogDelta, base_url_fingerprint, now_unix,
};

fn config_with_inventory() -> Config {
    config_with_inventory_at("http://127.0.0.1:18091/v1")
}

fn config_with_inventory_at(endpoint: &str) -> Config {
    crate::provider_catalog_live::reset_cache_for_test();
    let mut config: Config = toml::from_str(
        r#"
        provider = "primary"
        [providers.primary]
        kind = "openai-compatible"
        base_url = "http://127.0.0.1:18091/v1"
        api_key = "fixture-primary"
        [providers.secondary]
        kind = "openai-compatible"
        base_url = "http://127.0.0.1:18091/v1"
        api_key = "fixture-secondary"
    "#,
    )
    .unwrap();
    let secondary = config.resolve_provider_pin_identity("secondary").unwrap();
    config.provider_config_for_mut(&secondary).unwrap().base_url = Some(endpoint.into());
    for id in ["primary", "secondary"] {
        let identity = config.resolve_provider_pin_identity(id).unwrap();
        crate::provider_catalog_live::inventory_scope(&config, &identity).unwrap();
        let base = config.base_url_for_route(&identity);
        let ticket =
            crate::provider_catalog_live::begin_refresh_for_identity(identity.provider, id, &base);
        crate::provider_catalog_live::record_success_if_current(
            &ticket,
            ProviderCatalogDelta {
                provider: id.to_string(),
                base_url_fingerprint: base_url_fingerprint(&base),
                fetched_at: now_unix(),
                offerings: [
                    ("same-model", Some(true)),
                    ("text-only", Some(false)),
                    ("unknown", None),
                ]
                .into_iter()
                .map(|(model, tool_call)| CatalogOffering {
                    provider: id.to_string(),
                    wire_model_id: model.into(),
                    endpoint_key: "chat".into(),
                    model_type: Some("chat".into()),
                    tool_call,
                    ..Default::default()
                })
                .collect(),
            },
        )
        .unwrap();
    }
    config
}

fn document(provider: &str, model: &str) -> FleetTaskSpecDocument {
    let mut spec = task("bound");
    spec.worker = Some(FleetTaskWorkerProfile {
        route_version: Some(1),
        provider: Some(provider.into()),
        model: Some(model.into()),
        ..Default::default()
    });
    spec.scorer = Some(FleetScorerSpec::ExitCode);
    FleetTaskSpecDocument {
        name: Some("Bound task".into()),
        labels: BTreeMap::new(),
        security_policy: None,
        workers: Vec::new(),
        tasks: vec![spec],
        usage_ceiling: None,
    }
}

#[test]
fn selected_route_rechecks_the_owner_inventory_and_fleet_before_activation() -> Result<()> {
    let _home = crate::test_support::SealedHome::new();
    let _catalog = crate::provider_lake::lock_live_snapshot();
    let tmp = TempDir::new()?;
    let root = tmp.path();
    let config = config_with_inventory();
    let manager = test_manager(root)?.with_route_config(config.clone());
    let bound = || document("secondary", "same-model");
    let reject = |doc, expected: &str| {
        let error = manager.create_queued_run(doc, 1).unwrap_err();
        assert!(format!("{error:#}").contains(expected), "{error:#}");
    };
    let mut future = bound();
    future.tasks[0].worker.as_mut().unwrap().route_version = Some(2);
    reject(future, "route_version");
    reject(bound(), "not in the selected Fleet");
    select_test_fleet_with_provider(root, &[("pinned", "reviewer")], Some("primary"));
    add_fleet_model(root, "primary", "same-model", &[])?;
    reject(bound(), "not in the selected Fleet");
    for model in ["same-model", "text-only", "unknown"] {
        add_fleet_model(root, "secondary", model, &[])?;
    }
    reject(document("secondary", "text-only"), "does not support tools");
    reject(document("secondary", "unknown"), "is unknown");
    let mut conflict = bound();
    conflict.tasks[0].worker.as_mut().unwrap().agent_profile = Some("member:pinned".into());
    reject(conflict, "conflicts with the pinned provider");
    let secondary = config.resolve_provider_pin_identity("secondary").unwrap();
    manager.route_health.lock().record_failure_message(
        &config,
        &secondary,
        "same-model",
        codewhale_error_taxonomy::ErrorCategory::Authentication,
        "fixture credential refused",
    );
    reject(bound(), "readiness");
    assert!(manager.rebuild_state()?.runs.is_empty());
    let manager = test_manager(root)?.with_route_config(config.clone());
    let queued = manager.create_queued_run(bound(), 1)?;
    let state = manager.rebuild_state()?;
    let spec = &state.runs[&queued.run_id.0].task_specs[0];
    let worker = spec.worker.as_ref().unwrap();
    assert_eq!(worker.route_version, Some(1));
    assert!(worker.agent_profile.is_none());
    let launch = worker_runtime::fleet_task_to_worker_spec_with_profiles(
        "local",
        &queued.run_id.0,
        spec,
        &default_local_worker("local"),
        "fallback",
        root,
        root,
        &[],
        None,
    )?;
    assert!(!launch.runtime_profile.permissions.write);
    let runtime = worker_runtime::resolve_fleet_worker_runtime(
        root,
        spec,
        &default_local_worker("local"),
        launch,
        root.to_path_buf(),
        None,
        Some("fallback"),
        &[],
        Some(&config),
        &Default::default(),
    )?;
    assert_eq!(runtime.route.provider.as_deref(), Some("secondary"));
    assert_eq!(runtime.route.model, "same-model");
    assert!(runtime.pool.is_none());
    remove_fleet_model(root, "secondary", "same-model")?;
    let restarted = test_manager(root)?.with_route_config(config);
    let before = std::fs::read(restarted.ledger_path())?;
    let error = restarted.activate_run(&queued.run_id).unwrap_err();
    assert!(
        error.to_string().contains("not in the selected Fleet"),
        "{error:#}"
    );
    assert_eq!(std::fs::read(restarted.ledger_path())?, before);
    Ok(())
}

#[cfg(unix)]
#[test]
fn selected_route_receipts_preserve_reported_identity_and_reject_wrong_provider() -> Result<()> {
    let _home = crate::test_support::SealedHome::new();
    let _catalog = crate::provider_lake::lock_live_snapshot();
    let tmp = TempDir::new()?;
    let config = config_with_inventory();
    let manager = test_manager(tmp.path())?.with_route_config(config);
    add_fleet_model(tmp.path(), "secondary", "same-model", &[])?;
    for (reported, expected) in [
        ("secondary", FleetTaskResult::Pass),
        ("primary", FleetTaskResult::Fail),
    ] {
        let fake = fake_codewhale(
            &tmp,
            &format!(
                r#"#!/bin/sh
case " $* " in
  *" --model same-model --provider secondary "*) ;;
  *) exit 2 ;;
esac
printf '%s\n' '{{"type":"metadata","meta":{{"receipt_kind":"terminal","provider":"custom","provider_id":"{reported}","model":"same-model"}}}}'
printf '%s\n' '{{"type":"done"}}'
"#
            ),
        );
        let report = manager.create_run(document("secondary", "same-model"), 1)?;
        complete_with_fake_codewhale(&manager, &report.run_id, 1, &fake);
        let state = manager.rebuild_state()?;
        let receipt = &state.receipts[&format!("{}:bound", report.run_id.0)];
        let route = receipt.resolved_route.as_ref().unwrap();
        assert_eq!(route.provider_exact_id.as_deref(), Some(reported));
        assert_eq!(route.wire_model_id, "same-model");
        assert_eq!(receipt.result, expected);
        let artifact = receipt
            .artifacts
            .iter()
            .rfind(|item| item.kind == FleetArtifactKind::Receipt)
            .context("missing verifier evidence")?;
        let (bytes, size) =
            crate::fleet::artifacts::read_verified(tmp.path(), artifact, 1024 * 1024)?;
        assert_eq!(bytes.len() as u64, size);
        let evidence: Value = serde_json::from_slice(&bytes)?;
        assert_eq!(
            evidence.get("resolved_route"),
            Some(&serde_json::to_value(route)?),
            "verifier artifact {:?}: {evidence}",
            artifact.path
        );
    }
    Ok(())
}

#[test]
fn selected_route_rejects_rebound_provider_after_restart_without_changing_queue() -> Result<()> {
    let _home = crate::test_support::SealedHome::new();
    let _catalog = crate::provider_lake::lock_live_snapshot();
    let tmp = TempDir::new()?;
    let root = tmp.path();
    let config = config_with_inventory();
    let identity = config
        .resolve_provider_pin_identity("secondary")
        .map_err(anyhow::Error::msg)?;
    let connection = config.clone();
    let manager = test_manager(root)?.with_route_config(config);
    add_fleet_model(root, "secondary", "same-model", &[])?;
    let key = worker_runtime::selected_route::BINDING_KEY;
    let mut forged = document("secondary", "same-model");
    forged.tasks[0]
        .metadata
        .insert(key.into(), "provided".into());
    let failure = manager.create_queued_run(forged, 1).unwrap_err();
    assert!(failure.to_string().contains("reserved"), "{failure:#}");
    let queued = manager.create_queued_run(document("secondary", "same-model"), 1)?;
    let original =
        manager.rebuild_state()?.runs[&queued.run_id.0].task_specs[0].metadata[key].clone();
    let expected = crate::worker_model_pool::queued_connection(&connection, &identity, false)?;
    assert_eq!(original.as_str(), Some(expected.as_str()));
    drop(manager);

    let changed = config_with_inventory_at("http://127.0.0.1:18092/v1");
    let restarted = test_manager(root)?.with_route_config(changed);
    let before = std::fs::read(restarted.ledger_path())?;
    let failure = restarted.activate_run(&queued.run_id).unwrap_err();
    assert!(
        failure.to_string().contains("provider binding"),
        "{failure:#}"
    );
    assert_eq!(std::fs::read(restarted.ledger_path())?, before);
    let replacement = restarted.create_queued_run(document("secondary", "same-model"), 1)?;
    let state = restarted.rebuild_state()?;
    assert_eq!(
        state.runs[&queued.run_id.0].task_specs[0].metadata[key],
        original
    );
    assert_ne!(
        state.runs[&replacement.run_id.0].task_specs[0].metadata[key],
        original
    );
    Ok(())
}

#[test]
fn unchanged_provider_survives_fresh_inventory_after_queueing() -> Result<()> {
    let _home = crate::test_support::SealedHome::new();
    let _catalog = crate::provider_lake::lock_live_snapshot();
    let tmp = TempDir::new()?;
    let root = tmp.path();
    let config = config_with_inventory();
    let identity = config.resolve_provider_pin_identity("secondary").unwrap();
    let first = crate::provider_catalog_live::inventory_scope(&config, &identity)
        .unwrap()
        .0;
    let manager = test_manager(root)?.with_route_config(config);
    add_fleet_model(root, "secondary", "same-model", &[])?;
    let queued = manager.create_queued_run(document("secondary", "same-model"), 1)?;
    drop(manager);
    let _ = config_with_inventory_at("http://127.0.0.1:18092/v1");
    let restored = config_with_inventory();
    let current = crate::provider_catalog_live::inventory_scope(&restored, &identity)
        .unwrap()
        .0;
    assert_ne!(first, current);
    let restarted = test_manager(root)?.with_route_config(restored);
    restarted.activate_run(&queued.run_id)?;
    Ok(())
}
