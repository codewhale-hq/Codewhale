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

#[test]
fn bundled_agent_teams_embedded_client_closure_matches_conversion_hashes() {
    let conversion_bytes = AGENT_TEAMS_FILES
        .iter()
        .find_map(|(path, bytes)| (*path == "CONVERSION.json").then_some(*bytes))
        .expect("embedded CONVERSION.json");
    let conversion: serde_json::Value =
        serde_json::from_slice(conversion_bytes).expect("valid CONVERSION.json");
    let closures = conversion["client_closures"]
        .as_array()
        .expect("client_closures array");
    assert!(!closures.is_empty());
    for closure in closures {
        let files = closure["files"].as_object().expect("closure files map");
        for (relative, expected) in files {
            let expected = expected.as_str().expect("closure hash string");
            let bytes = AGENT_TEAMS_FILES
                .iter()
                .find_map(|(path, bytes)| (*path == relative.as_str()).then_some(*bytes))
                .unwrap_or_else(|| panic!("missing embedded closure file {relative}"));
            assert!(
                !bytes.windows(2).any(|pair| pair == b"\r\n"),
                "embedded closure file {relative} must use LF line endings"
            );
            let actual: String = Sha256::digest(bytes)
                .iter()
                .map(|byte| format!("{byte:02x}"))
                .collect();
            assert_eq!(actual, expected, "hash mismatch for {relative}");
        }
    }
}

#[test]
fn bundled_agent_teams_panel_says_running_only_for_a_live_team() {
    if std::process::Command::new("node")
        .arg("--version")
        .output()
        .is_err()
    {
        eprintln!("skipping the Agent Teams panel check because node is unavailable");
        return;
    }
    let client = AGENT_TEAMS_FILES
        .iter()
        .find_map(|(path, bytes)| (*path == "lib/client.js").then_some(*bytes))
        .expect("embedded panel");
    let temp = tempfile::tempdir().unwrap();
    let bundle = temp.path().join("client.js");
    let harness = temp.path().join("panel.test.js");
    fs::write(&bundle, client).unwrap();
    fs::write(&harness, include_str!("agent_teams_panel.test.js")).unwrap();
    let output = std::process::Command::new("node")
        .arg(&harness)
        .arg(&bundle)
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
}

#[test]
fn bundled_agent_teams_requires_a_fresh_native_review_and_honors_revocation() {
    use crate::host_services::{PersonVia, PluginApprover, ReviewApproval};
    let _policy = crate::activation::TestPolicyGuard::extension_host(true);
    let temp = tempfile::tempdir().unwrap();
    let home = temp.path().join("home");
    let workspace = temp.path().join("workspace");
    fs::create_dir_all(&home).unwrap();
    fs::create_dir_all(&workspace).unwrap();
    let cfg = crate::discovery::DiscoveryConfig {
        workspace: workspace.clone(),
        user_plugins_dir: home.join("plugins"),
        workspace_plugins_dir: workspace.join(".codewhale/plugins"),
        builtin_plugin_dirs: vec![materialize_at_home(&home).unwrap().unwrap()],
        state_path: home.join("plugins/state.json"),
    };
    let name = AGENT_TEAMS_BUNDLE_NAME;
    let mut registry = crate::discovery::discover_with_config(&cfg);
    let mut stale = registry.clone();
    let who = PluginApprover::person(PersonVia::App);
    let review = registry.host_service_review_for(name, &who).unwrap();
    let approve = |token| ReviewApproval {
        approved_by: who.clone(),
        host_services: Some(token),
    };
    assert!(
        registry
            .trust_reviewed(name, approve("outdated".into()))
            .is_err()
    );
    registry
        .trust_reviewed(name, approve(review.token.clone()))
        .unwrap();
    assert!(!registry.get(name).unwrap().enabled);
    assert!(stale.trust_reviewed(name, approve(review.token)).is_err());
    registry.enable_by(name, who.clone()).unwrap();
    let mut registry = crate::discovery::discover_with_config(&cfg);
    let first = registry.authority_for(name).unwrap();
    assert_eq!(
        crate::registry::reviewed_record(&first)
            .unwrap()
            .approved_by
            .as_ref(),
        Some(&who)
    );
    registry.disable(name).unwrap();
    assert!(crate::registry::verify_plugin_authority(&first).is_err());
    registry.enable_by(name, who.clone()).unwrap();
    let second = registry.authority_for(name).unwrap();
    registry.revoke_trust(name).unwrap();
    assert!(crate::registry::verify_plugin_authority(&second).is_err());
    assert!(!registry.get(name).unwrap().active());
    if let Some(revoked) = registry.authority_for(name) {
        assert!(crate::registry::verify_plugin_authority(&revoked).is_err());
    }
    assert!(registry.enable_by(name, who.clone()).is_err());
    let mut registry = crate::discovery::discover_with_config(&cfg);
    assert!(!registry.get(name).unwrap().trusted());
    registry
        .trust_and_enable_by(
            name,
            approve(registry.host_service_review_for(name, &who).unwrap().token),
            who.clone(),
        )
        .unwrap();
    assert!(registry.get(name).unwrap().active());
}

#[test]
fn inspection_reads_an_existing_bundle_without_creating_it_or_touching_its_stamp() {
    let home = tempfile::tempdir().unwrap();
    let root = snapshots_dir(&home.path().canonicalize().unwrap());
    let inspect = || {
        bundle_at(
            &root,
            AGENT_TEAMS_BUNDLE_NAME,
            AGENT_TEAMS_FILES,
            BundleAccess::Inspect,
        )
    };
    assert!(inspect().is_err());
    assert!(!root.exists());
    let snapshot = materialize_at_home(home.path()).unwrap().unwrap();
    let stamp = snapshot.join(STAMP_NAME);
    fs::OpenOptions::new()
        .write(true)
        .open(&stamp)
        .unwrap()
        .set_modified(std::time::SystemTime::UNIX_EPOCH)
        .unwrap();
    let before = fs::metadata(&stamp).unwrap().modified().unwrap();
    assert_eq!(inspect().unwrap(), snapshot);
    assert_eq!(fs::metadata(&stamp).unwrap().modified().unwrap(), before);
}
