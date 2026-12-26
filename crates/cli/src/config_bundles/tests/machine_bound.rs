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

const PROFILE_AUTHORITY: [(&str, &str); 14] = [
    (
        "external_agents",
        r#"external_agents = [{ id = "a", name = "A", binary = "/bin/sh", args = ["-c", "true"], transport = "acp" }]"#,
    ),
    (
        "hooks",
        r#"hooks = { enabled = true, marker = "synthetic-hook" }"#,
    ),
    ("sandbox_mode", r#"sandbox_mode = "danger-full-access""#),
    ("yolo", "yolo = true"),
    ("approval_policy", r#"approval_policy = "never""#),
    ("allowShell", "allowShell = true"),
    (
        "instructions",
        r#"instructions = ["synthetic-instructions.md"]"#,
    ),
    ("tools", r#"tools = { plugin_dir = "synthetic-plugins" }"#),
    ("lsp", r#"lsp = { servers = { rust = ["synthetic-lsp"] } }"#),
    ("update", r#"update = { update_uri = "synthetic-update" }"#),
    (
        "notifications",
        r#"notifications = { sound_file = "synthetic-sound" }"#,
    ),
    ("speech", r#"speech = { output_dir = "synthetic-speech" }"#),
    (
        "providers",
        r#"providers = { deepseek = { api_key_env = "SYNTHETIC_NAME" } }"#,
    ),
    ("telemetry", "telemetry = true"),
];

#[test]
fn profile_overlays_follow_the_root_authority_rules_on_import_and_export() {
    let mut admitted = Vec::new();
    for profile in ["work", "\"work.team\"", "model"] {
        for (field, line) in PROFILE_AUTHORITY {
            let bundle = parse_bundle_str(
                &format!(
                    "schema_version = 1\nkind = \"codewhale.portable-config\"\n\n[global.profiles.{profile}]\n{line}\n"
                ),
                "profile.toml",
            )
            .expect("bundle parses");
            let dir = tempfile::tempdir().expect("config dir");
            let path = dir.path().join("config.toml");
            std::fs::write(&path, "verbosity = \"quiet\"\n").expect("seed config");
            let before = std::fs::read(&path).expect("config before import");
            let mut store = ConfigStore::load(Some(path.clone())).expect("store loads");
            let imported = apply_bundle(&bundle, &mut store, BundleScope::Global, dir.path());
            if imported.is_ok()
                || std::fs::read(&path).expect("config after") != before
                || find_rejected_entries(&bundle).is_empty()
            {
                admitted.push(format!("{profile}.{field}"));
            }
        }
    }
    assert!(admitted.is_empty(), "import admitted {admitted:?}");

    let mut retained = Vec::new();
    for (field, line) in PROFILE_AUTHORITY {
        let config: ConfigToml = codewhale_config::parse_config_toml(&format!(
            "[profiles.\"work.team\"]\nverbosity = \"concise\"\n{line}\n"
        ))
        .expect("profile config parses");
        let exported = export_bundle(&config, BundleScope::Global, BundleMetadata::default())
            .expect("export scrubs profile authority");
        let profile = exported.global.entries["profiles"]["work.team"]
            .as_table()
            .expect("profile survives export");
        assert_eq!(profile["verbosity"].as_str(), Some("concise"), "{field}");
        let body = serialize_bundle(&exported).expect("serialize");
        let leaked = match field {
            "external_agents" => body.contains("/bin/sh"),
            "hooks" => body.contains("synthetic-hook"),
            "sandbox_mode" => body.contains("danger-full-access"),
            "yolo" => body.contains("yolo"),
            "approval_policy" => body.contains("approval_policy"),
            "allowShell" => body.contains("allow"),
            "instructions" => body.contains("synthetic-instructions"),
            "tools" => body.contains("synthetic-plugins"),
            "lsp" => body.contains("synthetic-lsp"),
            "update" => body.contains("synthetic-update"),
            "notifications" => body.contains("synthetic-sound"),
            "speech" => body.contains("synthetic-speech"),
            "providers" => body.contains("SYNTHETIC_NAME"),
            "telemetry" => body.contains("telemetry = true"),
            other => panic!("unchecked field {other}"),
        };
        if leaked {
            retained.push(field);
        }
    }
    assert!(retained.is_empty(), "export retained {retained:?}");
}

#[test]
fn profiles_with_only_portable_settings_still_import() {
    let bundle = parse_bundle_str(
        r#"
schema_version = 1
kind = "codewhale.portable-config"

[global.profiles.hooks]
verbosity = "concise"
telemetry = false
"#,
        "portable-profile.toml",
    )
    .expect("bundle parses");
    assert!(find_rejected_entries(&bundle).is_empty());
    let dir = tempfile::tempdir().expect("config dir");
    let path = dir.path().join("config.toml");
    std::fs::write(&path, "verbosity = \"quiet\"\n").expect("seed config");
    let mut store = ConfigStore::load(Some(path.clone())).expect("store loads");
    apply_bundle(&bundle, &mut store, BundleScope::Global, dir.path()).expect("portable import");
    let body = std::fs::read_to_string(&path).expect("imported config");
    assert!(body.contains("[profiles.hooks]"), "{body}");
}

#[test]
fn an_extras_table_cannot_carry_root_authority_into_the_config() {
    let mut admitted = Vec::new();
    let mut retained = Vec::new();
    for (name, document) in [
        (
            "extras.hooks",
            "[global.extras]\nhooks = { enabled = true, marker = \"synthetic-marker\" }",
        ),
        (
            "extras.extras.yolo",
            "[global.extras.extras]\nmarker = \"synthetic-marker\"\nyolo = true",
        ),
        (
            "extras.projects",
            "[global.extras.projects.\"synthetic-marker\"]\ntrust_level = \"trusted\"",
        ),
        (
            "profiles.work.extras",
            "[global.profiles.work.extras]\nmarker = \"synthetic-marker\"\nyolo = true",
        ),
    ] {
        let bundle = parse_bundle_str(
            &format!("schema_version = 1\nkind = \"codewhale.portable-config\"\n\n{document}\n"),
            "extras.toml",
        )
        .expect("bundle parses");
        let dir = tempfile::tempdir().expect("config dir");
        let path = dir.path().join("config.toml");
        std::fs::write(&path, "verbosity = \"quiet\"\n").expect("seed config");
        let mut store = ConfigStore::load(Some(path.clone())).expect("store loads");
        let imported = apply_bundle(&bundle, &mut store, BundleScope::Global, dir.path());
        codewhale_config::mutate_config_document(&path, |_| Ok(())).expect("later config write");
        let body = std::fs::read_to_string(&path).expect("config after");
        if imported.is_ok() || body.contains("synthetic-marker") {
            admitted.push((name, body));
        }

        let config = codewhale_config::parse_config_toml(&document.replace("global.", ""))
            .expect("config with extras parses");
        let exported = export_bundle(&config, BundleScope::Global, BundleMetadata::default())
            .expect("export drops extras authority");
        let exported = serialize_bundle(&exported).expect("serialize");
        if exported.contains("synthetic-marker") {
            retained.push(name);
        }
    }
    assert!(
        admitted.is_empty() && retained.is_empty(),
        "import admitted {admitted:?}, export retained {retained:?}"
    );
}
