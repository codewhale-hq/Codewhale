use super::*;
use std::fs;

#[test]
fn exclusive_publication_preserves_even_an_empty_destination() {
    let temp = tempfile::tempdir().unwrap();
    let stage = temp.path().join("stage");
    let destination = temp.path().join("destination");
    fs::create_dir(&stage).unwrap();
    fs::write(stage.join("complete"), b"complete").unwrap();
    fs::create_dir(&destination).unwrap();
    assert_eq!(
        publish_snapshot(&stage, &destination).unwrap_err().kind(),
        io::ErrorKind::AlreadyExists
    );
    assert_eq!(fs::read_dir(destination).unwrap().count(), 0);
    assert!(stage.join("complete").is_file());
}

#[test]
fn bundled_agent_teams_materializes_trusted_and_enabled_by_default_with_off_switch() {
    let temp = tempfile::tempdir().unwrap();
    let home = temp.path().join("home");
    let workspace = temp.path().join("workspace");
    fs::create_dir_all(&home).unwrap();
    fs::create_dir_all(&workspace).unwrap();

    let snapshot = materialize_at_home(&home)
        .unwrap()
        .expect("bundled agent-teams snapshot");
    let bundle_root = snapshot.join(AGENT_TEAMS_BUNDLE_NAME);
    let license = fs::read_to_string(bundle_root.join("LICENSE")).unwrap();
    assert!(license.contains("MIT License"));
    assert!(license.contains("程序员阿江"));
    assert!(bundle_root.join("plugin.json").is_file());
    assert!(bundle_root.join("lib/index.js").is_file());

    let discovery = crate::discovery::DiscoveryConfig {
        workspace: workspace.clone(),
        user_plugins_dir: home.join("plugins"),
        workspace_plugins_dir: workspace.join(".codewhale/plugins"),
        builtin_plugin_dirs: vec![snapshot],
        state_path: home.join("plugins/state.json"),
    };
    let mut registry = crate::discovery::discover_with_config(&discovery);
    let plugin = registry.get(AGENT_TEAMS_BUNDLE_NAME).expect("agent-teams");
    assert_eq!(plugin.scope, PluginScope::Builtin);
    assert_eq!(
        plugin.trust_status,
        crate::types::PluginTrustStatus::Trusted
    );
    assert!(plugin.enabled);
    assert!(plugin.staged_root.is_some());
    assert!(plugin.inventory.native > 0);

    registry.disable(AGENT_TEAMS_BUNDLE_NAME).unwrap();
    let disabled = registry.get(AGENT_TEAMS_BUNDLE_NAME).expect("agent-teams");
    assert!(!disabled.enabled);
    assert_eq!(
        disabled.trust_status,
        crate::types::PluginTrustStatus::Trusted
    );

    let reloaded = crate::discovery::discover_with_config(&discovery);
    let reloaded_plugin = reloaded.get(AGENT_TEAMS_BUNDLE_NAME).expect("agent-teams");
    assert!(!reloaded_plugin.enabled);
    assert_eq!(
        reloaded_plugin.trust_status,
        crate::types::PluginTrustStatus::Trusted
    );
}

#[test]
fn bundled_agent_teams_verifies_authority_without_persisted_state_and_revokes_on_disable() {
    let temp = tempfile::tempdir().unwrap();
    let home = temp.path().join("home");
    let workspace = temp.path().join("workspace");
    fs::create_dir_all(&home).unwrap();
    fs::create_dir_all(&workspace).unwrap();

    let snapshot = materialize_at_home(&home)
        .unwrap()
        .expect("bundled agent-teams snapshot");
    let discovery = crate::discovery::DiscoveryConfig {
        workspace: workspace.clone(),
        user_plugins_dir: home.join("plugins"),
        workspace_plugins_dir: workspace.join(".codewhale/plugins"),
        builtin_plugin_dirs: vec![snapshot],
        state_path: home.join("plugins/state.json"),
    };
    assert!(!discovery.state_path.exists());

    let mut registry = crate::discovery::discover_with_config(&discovery);
    let plugin = registry.get(AGENT_TEAMS_BUNDLE_NAME).expect("agent-teams");
    assert!(plugin.enabled && plugin.trusted() && plugin.staged_root.is_some());
    assert!(
        !plugin
            .diagnostics
            .iter()
            .any(|item| item.code == "runtime-snapshot-recovery-failed"),
        "unexpected recovery diagnostic: {:?}",
        plugin.diagnostics
    );

    let authority = registry
        .authority_for(AGENT_TEAMS_BUNDLE_NAME)
        .expect("bundled authority");
    assert!(
        crate::registry::capture_plugin_state_authority(&authority, None)
            .expect("fresh-profile state authority")
            .is_none()
    );
    crate::registry::verify_plugin_state_authority(&authority)
        .expect("fresh-profile verify_plugin_state_authority");
    crate::registry::verify_plugin_authority(&authority)
        .expect("fresh-profile verify_plugin_authority");
    let record = crate::registry::reviewed_record(&authority).expect("fresh-profile record");
    assert!(record.host_services.is_empty());

    registry.disable(AGENT_TEAMS_BUNDLE_NAME).unwrap();
    assert!(
        crate::registry::capture_plugin_state_authority(&authority, None).is_err(),
        "disabled bundled plugin must fail closed"
    );
    assert!(
        crate::registry::verify_plugin_authority(&authority).is_err(),
        "disabled bundled plugin must fail verify_plugin_authority"
    );
}
