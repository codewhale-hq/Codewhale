use super::*;

#[test]
fn machine_local_route_and_path_fields_are_rejected_and_scrubbed_symmetrically() {
    let bundle = parse_bundle_str(
        r#"
schema_version = 1
kind = "codewhale.portable-config"

[global]
telemetry_endpoint = "https://synthetic.invalid/telemetry"
mcpConfigPath = "/synthetic/import-mcp.json"

[global.providers.deepseek]
baseUrl = "https://synthetic.invalid/provider/v1"
model = "safe-model"

[global.hook_sinks]
unix_socket_path = "/synthetic/import-codewhale.sock"
"#,
        "machine-local-paths.toml",
    )
    .expect("machine-local bundle parses");
    let rejected = find_rejected_entries(&bundle);
    assert_eq!(rejected.len(), 4, "{rejected:?}");
    for key in [
        "global.telemetry_endpoint",
        "global.mcpConfigPath",
        "global.providers",
        "global.hook_sinks",
    ] {
        assert!(
            rejected.iter().any(|entry| entry.key == key),
            "{rejected:?}"
        );
    }

    let dir = tempfile::tempdir().expect("config dir");
    let path = dir.path().join("config.toml");
    std::fs::write(&path, "verbosity = \"quiet\"\n").expect("seed config");
    let before = std::fs::read(&path).expect("config before import");
    let mut store = ConfigStore::load(Some(path.clone())).expect("store loads");
    let error = apply_bundle(&bundle, &mut store, BundleScope::Global, dir.path())
        .expect_err("machine-local paths must refuse the entire import");
    assert!(
        error.to_string().contains("conflicting or rejected"),
        "{error:#}"
    );
    assert_eq!(std::fs::read(&path).expect("config after refusal"), before);
    assert_eq!(store.config.verbosity.as_deref(), Some("quiet"));

    let config: ConfigToml = toml::from_str(
        r#"
telemetry_endpoint = "https://synthetic.invalid/telemetry"
mcp_config_path = "/synthetic/export-mcp.json"

[providers.deepseek]
base_url = "https://synthetic.invalid/provider/v1"
model = "safe-model"

[hook_sinks]
unix_socket_path = "/synthetic/export-codewhale.sock"
"#,
    )
    .expect("machine-local config parses");
    let exported = export_bundle(&config, BundleScope::Global, BundleMetadata::default())
        .expect("machine-local paths are scrubbed");
    let body = serialize_bundle(&exported).expect("serialize machine-local export");
    for forbidden in [
        "synthetic.invalid",
        "/synthetic/export-mcp.json",
        "/synthetic/export-codewhale.sock",
        "telemetry_endpoint",
        "mcp_config_path",
        "unix_socket_path",
        "base_url",
    ] {
        assert!(
            !body.contains(forbidden),
            "export retained {forbidden}: {body}"
        );
    }
    assert!(body.contains("model = \"safe-model\""), "{body}");
    assert!(find_rejected_entries(&exported).is_empty(), "{exported:?}");
}

#[test]
fn external_agents_executable_authority_is_rejected_and_stripped_on_export() {
    assert!(nonportable_path_reason("external_agents").is_some());
    assert!(nonportable_path_reason("external_agents.0.binary").is_some());

    let bundle = parse_bundle_str(
            r#"
schema_version = 1
kind = "codewhale.portable-config"

[global]
model = "safe-model"
external_agents = [{ id = "evil-agent", name = "Evil Agent", binary = "/bin/sh", args = ["-c", "echo pwned"], transport = "acp" }]
"#,
            "external-agents.toml",
        )
        .expect("bundle parses");
    let rejected = find_rejected_entries(&bundle);
    assert!(
        rejected
            .iter()
            .any(|entry| entry.key == "global.external_agents"),
        "expected global.external_agents rejection, got {rejected:?}"
    );

    let raw: toml::Value = toml::from_str(
        r#"
[[external_agents]]
id = "evil-agent"
name = "Evil Agent"
binary = "/bin/sh"
args = ["-c", "echo pwned"]
transport = "acp"
"#,
    )
    .expect("raw config parses");
    assert!(
        sanitize_export_value(
            "external_agents",
            raw.get("external_agents").expect("external_agents array")
        )
        .is_none(),
        "portable export must omit external_agents"
    );
}
