use super::*;

#[test]
fn default_probe_request_is_fully_offline() {
    let request = DoctorProbeRequest::default();
    assert!(!request.should_check_updates());
    assert!(!request.should_probe_api(false));
    assert!(!request.should_probe_api(true));
    assert!(!request.should_probe_mcp());
    assert!(!request.should_probe_search());
}

fn ds4_config() -> codewhale_runtime::config::Config {
    let mut providers = codewhale_runtime::config::ProvidersConfig::default();
    providers.custom.insert(
        "ds4".to_string(),
        codewhale_runtime::config::ProviderConfig {
            kind: Some("openai-compatible".to_string()),
            base_url: Some("http://127.0.0.1:8000/v1".to_string()),
            model: Some("deepseek-v4-flash".to_string()),
            auth_mode: Some("none".to_string()),
            ..Default::default()
        },
    );
    {
        let __cw_config_init_0_0 = Some("ds4".to_string());
        let __cw_config_init_0_1 = Some(providers);
        let mut __cw_config_init_0_value: codewhale_runtime::config::Config = Default::default();
        __cw_config_init_0_value.provider = __cw_config_init_0_0;
        __cw_config_init_0_value.providers = __cw_config_init_0_1;
        __cw_config_init_0_value
    }
}

#[test]
fn recognizes_only_the_explicit_keyless_local_ds4_route() {
    let ds4 = ds4_config();
    assert!(is_keyless_ds4_route(&ds4));

    let mut hosted = ds4.clone();
    hosted
        .providers
        .as_mut()
        .and_then(|providers| providers.custom.get_mut("ds4"))
        .expect("DS4 config")
        .base_url = Some("https://ds4.example/v1".to_string());
    assert!(!is_keyless_ds4_route(&hosted));
}

#[test]
fn ds4_probe_error_reports_status_without_response_body() {
    let mut config = ds4_config();
    config
        .providers
        .as_mut()
        .and_then(|providers| providers.custom.get_mut("ds4"))
        .expect("DS4 config")
        .base_url = Some("http://user:secret@127.0.0.1:8000/v1?token=secret".to_string());
    let message = ds4_probe_error(
        &config,
        "Failed to list models: HTTP 404: secret backend response",
    );

    assert!(message.contains("HTTP 404"));
    assert!(!message.contains("secret backend response"));
    assert!(!message.contains("secret"));
}

#[test]
fn update_renderer_omits_untrusted_release_tags_and_errors() {
    let release_sentinel = "v9.9.9?token=doctor-update-sentinel";
    let error_sentinel = "https://user:doctor-update-error-sentinel@example.test/path";

    let metadata = doctor_update_report("0.9.3", Ok::<String, ()>(release_sentinel.to_string()));
    let transport = doctor_update_report("0.9.3", Err(error_sentinel.to_string()));
    let rendered = [
        doctor_update_report_lines(&metadata, "codewhale update").join("\n"),
        doctor_update_report_lines(&transport, "codewhale update").join("\n"),
    ]
    .join("\n");

    assert_eq!(metadata, DoctorUpdateReport::ReleaseMetadataInvalid);
    assert_eq!(transport, DoctorUpdateReport::ReleaseCheckFailed);
    assert!(!rendered.contains(release_sentinel));
    assert!(!rendered.contains(error_sentinel));
    assert!(rendered.contains("details omitted"));
}

#[test]
fn update_renderer_canonicalizes_safe_release_tags() {
    let report = doctor_update_report("0.9.3", Ok::<String, ()>(" v0.9.4 ".to_string()));
    assert_eq!(
        doctor_update_report_lines(&report, "codewhale update"),
        vec![
            "latest: v0.9.4".to_string(),
            "Update available. Run `codewhale update` to install.".to_string(),
        ]
    );
}

#[test]
fn update_renderer_names_the_package_manager_for_managed_installs() {
    let report = doctor_update_report("0.9.3", Ok::<String, ()>("v0.9.4".to_string()));
    let npm = codewhale_release::InstallMethod::Npm.update_command();
    let lines = doctor_update_report_lines(&report, npm);
    assert_eq!(
        lines[1],
        "Update available. Run `npm install -g codewhale@latest` to install."
    );
    assert!(
        !lines.join("\n").contains("`codewhale update`"),
        "an npm-owned binary must not be told to self-update: {lines:?}"
    );
}

#[test]
fn live_probe_flags_open_only_their_owned_boundary() {
    let update = DoctorProbeRequest {
        check_updates: true,
        ..DoctorProbeRequest::default()
    };
    assert!(update.should_check_updates());
    assert!(!update.should_probe_api(false));
    assert!(!update.should_probe_api(true));

    let hosted = DoctorProbeRequest {
        probe_api: true,
        ..DoctorProbeRequest::default()
    };
    assert!(hosted.should_probe_api(false));
    assert!(!hosted.should_probe_api(true));

    let local = DoctorProbeRequest {
        probe_local: true,
        ..DoctorProbeRequest::default()
    };
    assert!(!local.should_probe_api(false));
    assert!(local.should_probe_api(true));

    let search = DoctorProbeRequest {
        probe_search: true,
        ..DoctorProbeRequest::default()
    };
    assert!(search.should_probe_search());
    assert!(!search.should_check_updates());
    assert!(!search.should_probe_api(false));
    assert!(!search.should_probe_mcp());
}

#[tokio::test]
async fn search_probe_counts_any_http_response_as_transport_only() {
    use wiremock::matchers::{method, path};
    use wiremock::{Mock, MockServer, ResponseTemplate};

    let server = MockServer::start().await;
    Mock::given(method("HEAD"))
        .and(path("/"))
        .respond_with(ResponseTemplate::new(401))
        .expect(1)
        .mount(&server)
        .await;
    let config = {
        let __cw_config_init_1_0 = Some(codewhale_runtime::config::SearchConfig {
            image_provider: None,
            provider: Some(codewhale_runtime::config::SearchProvider::DuckDuckGo),
            base_url: Some(server.uri()),
            api_key: None,
            native: None,
            third_party: None,
        });
        let mut __cw_config_init_1_value: codewhale_runtime::config::Config = Default::default();
        __cw_config_init_1_value.search = __cw_config_init_1_0;
        __cw_config_init_1_value
    };

    let report = doctor_search_probe(
        &config,
        DoctorProbeRequest {
            probe_search: true,
            ..DoctorProbeRequest::default()
        },
    )
    .await;
    let lines = doctor_search_probe_lines(&report).join("\n");

    assert!(matches!(
        report,
        DoctorSearchProbeReport::Reachable { status: 401, .. }
    ));
    assert!(lines.contains("responded (HTTP 401)"), "{lines}");
    assert!(lines.contains("Transport only"), "{lines}");
    assert!(lines.contains("authentication and search results were not tested"));
    assert!(!lines.contains("search successful"));
    let requests = server.received_requests().await.expect("recorded probe");
    assert_eq!(requests.len(), 1);
    assert!(requests[0].url.query().is_none());
    assert!(requests[0].body.is_empty());
    assert!(requests[0].headers.get("authorization").is_none());
    assert!(requests[0].headers.get("x-api-key").is_none());
    assert!(requests[0].headers.get("cookie").is_none());
}

#[tokio::test]
async fn search_probe_does_not_follow_redirects() {
    use wiremock::matchers::{method, path};
    use wiremock::{Mock, MockServer, ResponseTemplate};

    let server = MockServer::start().await;
    Mock::given(method("HEAD"))
        .and(path("/"))
        .respond_with(ResponseTemplate::new(302).insert_header("Location", "/redirected"))
        .expect(1)
        .mount(&server)
        .await;
    Mock::given(method("HEAD"))
        .and(path("/redirected"))
        .respond_with(ResponseTemplate::new(200))
        .expect(0)
        .mount(&server)
        .await;
    let config = {
        let __cw_config_init_2_0 = Some(codewhale_runtime::config::SearchConfig {
            image_provider: None,
            provider: Some(codewhale_runtime::config::SearchProvider::Searxng),
            base_url: Some(server.uri()),
            api_key: None,
            native: None,
            third_party: None,
        });
        let mut __cw_config_init_2_value: codewhale_runtime::config::Config = Default::default();
        __cw_config_init_2_value.search = __cw_config_init_2_0;
        __cw_config_init_2_value
    };

    let report = doctor_search_probe(
        &config,
        DoctorProbeRequest {
            probe_search: true,
            ..DoctorProbeRequest::default()
        },
    )
    .await;

    assert!(matches!(
        report,
        DoctorSearchProbeReport::Reachable { status: 302, .. }
    ));
}

#[tokio::test]
async fn search_probe_respects_network_policy_without_contacting_the_authority() {
    let config = {
        let __cw_config_init_3_0 = Some(codewhale_runtime::config::SearchConfig {
            image_provider: None,
            provider: Some(codewhale_runtime::config::SearchProvider::Searxng),
            base_url: Some("https://search.example/private?token=secret".to_string()),
            api_key: None,
            native: None,
            third_party: None,
        });
        let __cw_config_init_3_1 = Some(codewhale_config::NetworkPolicyToml {
            default: "allow".to_string(),
            deny: vec!["search.example".to_string()],
            ..Default::default()
        });
        let mut __cw_config_init_3_value: codewhale_runtime::config::Config = Default::default();
        __cw_config_init_3_value.search = __cw_config_init_3_0;
        __cw_config_init_3_value.network = __cw_config_init_3_1;
        __cw_config_init_3_value
    };

    let report = doctor_search_probe(
        &config,
        DoctorProbeRequest {
            probe_search: true,
            ..DoctorProbeRequest::default()
        },
    )
    .await;
    let lines = doctor_search_probe_lines(&report).join("\n");

    assert_eq!(
        report,
        DoctorSearchProbeReport::PolicyDenied {
            authority: "https://search.example".to_string()
        }
    );
    assert!(!lines.contains("private"));
    assert!(!lines.contains("token"));
    assert!(!lines.contains("secret"));
}

#[tokio::test]
async fn search_probe_skips_the_default_provider_when_web_search_is_disabled() {
    let mut config = codewhale_runtime::config::Config::default();
    config
        .set_feature("web_search", false)
        .expect("known feature");

    let report = doctor_search_probe(
        &config,
        DoctorProbeRequest {
            probe_search: true,
            ..DoctorProbeRequest::default()
        },
    )
    .await;

    assert_eq!(report, DoctorSearchProbeReport::FeatureDisabled);
    assert!(
        doctor_search_probe_lines(&report)
            .join("\n")
            .contains("web_search feature is disabled")
    );
}

#[test]
fn explicit_codewhale_home_owns_every_default_user_path() {
    let _lock = crate::test_support::lock_test_env();
    let temp = tempfile::tempdir().expect("temp home");
    let home = temp.path().join("isolated-codewhale-home");
    let _home = crate::test_support::EnvVarGuard::set("CODEWHALE_HOME", home.as_os_str());
    let _config = crate::test_support::EnvVarGuard::remove("CODEWHALE_CONFIG_PATH");
    let _legacy_config = crate::test_support::EnvVarGuard::remove("DEEPSEEK_CONFIG_PATH");
    let _automations = crate::test_support::EnvVarGuard::remove("CODEWHALE_AUTOMATIONS_DIR");
    let _legacy_automations = crate::test_support::EnvVarGuard::remove("DEEPSEEK_AUTOMATIONS_DIR");
    let _tasks = crate::test_support::EnvVarGuard::remove("CODEWHALE_TASKS_DIR");
    let _legacy_tasks = crate::test_support::EnvVarGuard::remove("DEEPSEEK_TASKS_DIR");
    let _runtime = crate::test_support::EnvVarGuard::remove("CODEWHALE_RUNTIME_DIR");
    let _legacy_runtime = crate::test_support::EnvVarGuard::remove("DEEPSEEK_RUNTIME_DIR");

    let report = DoctorPathReport::resolve(None).expect("resolve doctor paths");
    let task_manager_root = codewhale_engine::task_manager::default_tasks_dir();
    let runtime_config =
        codewhale_engine::runtime_threads::manager::RuntimeThreadManagerConfig::from_task_data_dir(
            task_manager_root.clone(),
        );
    let (secrets, legacy_secrets) =
        codewhale_secrets::FileKeyringStore::default_paths_read_only().expect("secret paths");

    assert_eq!(report.home, home);
    assert_eq!(report.config, home.join("config.toml"));
    assert_eq!(report.settings, home.join("settings.toml"));
    assert_eq!(report.sessions, home.join("sessions"));
    assert_eq!(report.logs, home.join("logs"));
    assert_eq!(report.automations, home.join("automations"));
    assert_eq!(report.task_manager_root, task_manager_root);
    assert_eq!(report.task_manager_tasks, task_manager_root.join("tasks"));
    assert_eq!(
        report.task_manager_artifacts,
        task_manager_root.join("artifacts")
    );
    assert_eq!(report.runtime_store, runtime_config.data_dir);
    assert_eq!(
        report.runtime_events,
        runtime_config.data_dir.join("events")
    );
    assert_eq!(
        report.personal_fleet_definitions,
        codewhale_engine::fleet::exact::personal_fleet_definitions_dir().expect("personal fleets")
    );
    assert_eq!(
        report.personal_fleet_agents,
        codewhale_engine::fleet::profile::personal_agent_profile_dir().expect("personal agents")
    );
    assert_eq!(report.secrets, secrets);
    assert_eq!(legacy_secrets, None);
    assert_eq!(report.entries().len(), 14);
    let json = serde_json::to_value(&report).expect("serialize path snapshot");
    for (label, path) in report.entries() {
        assert_eq!(
            json[label].as_str(),
            Some(path.to_string_lossy().as_ref()),
            "human and JSON path snapshots diverged for {label}"
        );
    }
    assert!(
        !home.exists(),
        "path reporting must not create the configured home"
    );
}

#[test]
fn explicit_relative_config_matches_the_canonical_loader_path() {
    let relative = Path::new("fixtures/relative-doctor-config.toml");
    let expected = codewhale_config::resolve_config_path(Some(relative.to_path_buf()))
        .expect("canonical config path");

    let report = DoctorPathReport::resolve(Some(relative)).expect("resolve doctor paths");

    assert_eq!(report.config, expected);
    assert!(report.config.is_absolute());
}

#[test]
fn path_report_json_contains_no_secret_file_contents() {
    let _lock = crate::test_support::lock_test_env();
    let temp = tempfile::tempdir().expect("temp home");
    let home = temp.path().join("isolated-codewhale-home");
    let secret_path = home.join("secrets").join("secrets.json");
    std::fs::create_dir_all(secret_path.parent().unwrap()).expect("secret dir fixture");
    let sentinel = "doctor-path-report-secret-sentinel";
    std::fs::write(&secret_path, sentinel).expect("secret fixture");
    let _home = crate::test_support::EnvVarGuard::set("CODEWHALE_HOME", home.as_os_str());

    let report = DoctorPathReport::resolve(None).expect("resolve doctor paths");
    let json = serde_json::to_string(&report).expect("serialize path report");

    assert!(!json.contains(sentinel));
    assert_eq!(std::fs::read_to_string(secret_path).unwrap(), sentinel);
}

#[test]
fn human_and_json_backend_reports_never_include_secret_file_contents() {
    let _lock = crate::test_support::lock_test_env();
    let temp = tempfile::tempdir().expect("temp home");
    let home = temp.path().join("isolated-codewhale-home");
    let secret_path = home.join("secrets").join("secrets.json");
    std::fs::create_dir_all(secret_path.parent().unwrap()).expect("secret dir fixture");
    let sentinel = "doctor-render-secret-sentinel";
    std::fs::write(&secret_path, format!("not-json:{sentinel}")).expect("secret fixture");
    let _home = crate::test_support::EnvVarGuard::set("CODEWHALE_HOME", home.as_os_str());
    let _backend = crate::test_support::EnvVarGuard::set("CODEWHALE_SECRET_BACKEND", "file");

    let diagnostic = codewhale_secrets::diagnose_secret_backend();
    let human = secret_backend_human_lines(&diagnostic).join("\n");
    let json = serde_json::to_string(&diagnostic).expect("serialize backend diagnostic");

    assert!(!human.contains(sentinel));
    assert!(!json.contains(sentinel));
    assert_eq!(
        std::fs::read_to_string(secret_path).unwrap(),
        format!("not-json:{sentinel}")
    );
}

#[test]
fn structural_url_authority_omits_every_secret_capable_component() {
    let sentinels = [
        "URL-USER-SENTINEL",
        "URL-PASSWORD-SENTINEL",
        "URL-PATH-SENTINEL",
        "URL-QUERY-KEY-SENTINEL",
        "URL-QUERY-VALUE-SENTINEL",
        "URL-FRAGMENT-SENTINEL",
    ];
    let raw = format!(
        "https://{}:{}@example.invalid:8443/{}/child?{}={}#{}",
        sentinels[0], sentinels[1], sentinels[2], sentinels[3], sentinels[4], sentinels[5]
    );

    let authority = codewhale_config::structural_url_authority(&raw);

    assert_eq!(authority, "https://example.invalid:8443");
    for sentinel in sentinels {
        assert!(!authority.contains(sentinel));
    }
    assert_eq!(
        codewhale_config::structural_url_authority("http://[::1]:9000/private?token=review-secret"),
        "http://[::1]:9000"
    );
}

#[test]
fn credential_shaped_config_values_are_flagged_by_key_name_only() {
    // Fixture tokens stay low-entropy on purpose: realistic random strings
    // trip secret scanners (GitGuardian flagged the originals as live credentials).
    let raw = r#"
# comment with sk-not-a-real-line
model = "deepseek-v4-flash"
base_url = "https://api.moonshot.ai/kimi-code/v1"
chatgpt_access_token = "eyJ0000000000000000000000000"
moonshot_api_key = "[redacted]"
provider_api_key = "sk-test0000000000000000"
workspace_token_note = "short"
random_id = "0123456789abcdef0123456789abcdef"
"#;
    let flagged = super::config_credential_shaped_keys(raw);
    assert_eq!(flagged, vec!["chatgpt_access_token", "provider_api_key"]);
}

#[test]
fn credential_scan_ignores_urls_models_and_redacted_entries() {
    let raw = r#"
model = "kimi-k3-instruct-preview-2026"
endpoint = "https://example.com/v1?key=nope"
api_key = "[redacted]"
"#;
    assert!(super::config_credential_shaped_keys(raw).is_empty());
}

#[test]
fn latest_session_route_ignores_boot_owners_and_oversized_files() {
    use codewhale_engine::session_manager::{SessionManager, create_saved_session};
    use codewhale_models::{ContentBlock, Message, Role};

    let dir = tempfile::tempdir().expect("tempdir");
    let workspace = dir.path().join("ws");
    std::fs::create_dir_all(&workspace).expect("workspace");
    let sessions = dir.path().join("sessions");
    let manager = SessionManager::new(sessions.clone()).expect("session manager");
    let msg = Message {
        role: Role::User,
        content: vec![ContentBlock::Text {
            text: "hi".to_string(),
            cache_control: None,
        }],
    };
    let mut session = create_saved_session(&[msg], "deepseek-flash", &workspace, 0, None);
    session.metadata.model_provider_id = Some("google".to_string());
    session.metadata.model = "gemini-4-hydrogen".to_string();
    let saved_id = session.metadata.id.clone();
    manager.save_session(&session).expect("save session");

    std::thread::sleep(std::time::Duration::from_millis(20));
    std::fs::write(
        sessions.join("session_boot_owners.json"),
        format!("{{\"{saved_id}\": \"owner-1\"}}\n"),
    )
    .expect("write boot owners");
    std::fs::write(
        sessions.join("corrupt-newest.json"),
        "not valid session json",
    )
    .expect("write corrupt");

    let line = super::latest_session_route_line(&sessions, "deepseek", "deepseek-flash")
        .expect("latest session route line");
    assert!(line.contains("google / gemini-4-hydrogen"), "{line}");
    assert!(
        line.contains("differs from the configured default"),
        "{line}"
    );
    assert!(
        !line.contains("because that session switched with /provider"),
        "{line}"
    );
}

#[test]
fn doctor_detail_is_short_unless_a_flag_needs_the_sections() {
    assert_eq!(
        DoctorDetail::from_flags(false, false, false),
        DoctorDetail::Short
    );
    assert_eq!(
        DoctorDetail::from_flags(true, false, false),
        DoctorDetail::Full
    );
    assert_eq!(
        DoctorDetail::from_flags(false, false, true),
        DoctorDetail::Full
    );
    assert_eq!(
        DoctorDetail::from_flags(false, true, false),
        DoctorDetail::All
    );
    assert_eq!(
        DoctorDetail::from_flags(true, true, true),
        DoctorDetail::All
    );
}

#[test]
fn short_report_splits_the_verdict_from_its_next_step() {
    let lines = short_report_lines(
        "Not ready: the deepseek route has no verified key → save one with /connect in Codewhale.",
        &[
            DoctorShortCheck::Works("Codewhale 0.10.5 is installed".to_string()),
            DoctorShortCheck::NeedsAttention("Model deepseek / deepseek-v4-flash".to_string()),
            DoctorShortCheck::Note("No settings file yet".to_string()),
        ],
    );
    assert_eq!(
        lines,
        vec![
            "Not ready: the deepseek route has no verified key.".to_string(),
            String::new(),
            "Works:".to_string(),
            "  ✓ Codewhale 0.10.5 is installed".to_string(),
            "  · No settings file yet".to_string(),
            "Needs attention:".to_string(),
            "  ! Model deepseek / deepseek-v4-flash".to_string(),
            "Next step:".to_string(),
            "  Save one with /connect in Codewhale.".to_string(),
            String::new(),
            SHORT_REPORT_FOOTER.to_string(),
        ]
    );
}

#[test]
fn short_report_for_a_ready_setup_says_nothing_needs_attention() {
    let lines = short_report_lines(
        "Ready: setup is complete.",
        &[DoctorShortCheck::Works("Model deepseek".to_string())],
    );
    assert_eq!(lines[0], "Ready: setup is complete.");
    let attention = lines
        .iter()
        .position(|line| line == "Needs attention:")
        .expect("attention heading");
    assert_eq!(lines[attention + 1], "  nothing");
    assert_eq!(lines[attention + 3], format!("  {SHORT_REPORT_READY_STEP}"));
    assert!(
        lines.len() <= 14,
        "short report grew to {} lines",
        lines.len()
    );
}

#[test]
fn short_report_does_not_point_at_a_section_it_does_not_print() {
    let lines = short_report_lines(
        "Not ready: the live deepseek API check failed → see API Connectivity below; `codewhale auth set --provider deepseek` replaces a rejected key.",
        &[],
    );
    assert!(lines.iter().all(|line| !line.contains("below")));
    assert!(lines.contains(
        &"  `codewhale auth set --provider deepseek` replaces a rejected key.".to_string()
    ));
    assert!(lines.contains(&"  nothing was confirmed".to_string()));
}

#[test]
fn active_env_overrides_reports_sorted_names_without_values() {
    let secret_sentinel = "doctor-env-override-secret-sentinel";
    let route_sentinel = "doctor-env-route-sentinel";
    let names = active_env_override_names_from([
        ("DEEPSEEK_MODEL", route_sentinel),
        ("CODEWHALE_API_KEY", secret_sentinel),
        ("CODEWHALE_PROVIDER", "deepseek"),
        ("CODEWHALE_BLANK", "   "),
        ("DEEPSEEK_EMPTY", ""),
        ("CODEWHALE_", "ignored"),
        ("DEEPSEEK_", "ignored"),
        ("OPENAI_API_KEY", secret_sentinel),
        ("PATH", "/usr/bin"),
    ]);

    assert_eq!(
        names,
        vec![
            "CODEWHALE_API_KEY".to_string(),
            "CODEWHALE_PROVIDER".to_string(),
            "DEEPSEEK_MODEL".to_string(),
        ]
    );
    let human = env_override_human_line(&names).expect("human line");
    let json = serde_json::to_string(&names).expect("serialize env overrides");
    assert!(human.contains("CODEWHALE_API_KEY, CODEWHALE_PROVIDER, DEEPSEEK_MODEL"));
    assert!(!human.contains(secret_sentinel));
    assert!(!human.contains(route_sentinel));
    assert!(!json.contains(secret_sentinel));
    assert!(!json.contains(route_sentinel));
    assert_eq!(env_override_human_line(&[]), None);

    let forwarded = |source: &'static str, endpoint: &'static str| {
        active_env_override_names_from([
            ("CODEWHALE_TELEMETRY", "false"),
            ("CODEWHALE_TELEMETRY_FLOOR", "0"),
            ("CODEWHALE_TELEMETRY_SOURCE", source),
            ("CODEWHALE_TELEMETRY_ENDPOINT", endpoint),
        ])
    };
    assert!(forwarded("config", codewhale_config::DEFAULT_TELEMETRY_ENDPOINT).is_empty());
    assert_eq!(
        forwarded("env", "https://example.test/v1"),
        ["CODEWHALE_TELEMETRY", "CODEWHALE_TELEMETRY_ENDPOINT"]
    );
}

#[test]
fn active_env_overrides_reads_live_process_env_without_leaking_values() {
    let _lock = crate::test_support::lock_test_env();
    let sentinel = "doctor-live-env-secret-sentinel";
    let _cw = crate::test_support::EnvVarGuard::set("CODEWHALE_TEST_DOCTOR_OVERRIDE", sentinel);
    let _ds = crate::test_support::EnvVarGuard::set("DEEPSEEK_TEST_DOCTOR_OVERRIDE", sentinel);
    let _blank = crate::test_support::EnvVarGuard::set("CODEWHALE_TEST_DOCTOR_BLANK", "  ");

    let names = active_env_override_names();
    let human = env_override_human_line(&names).expect("human line");

    assert!(names.contains(&"CODEWHALE_TEST_DOCTOR_OVERRIDE".to_string()));
    assert!(names.contains(&"DEEPSEEK_TEST_DOCTOR_OVERRIDE".to_string()));
    assert!(!names.contains(&"CODEWHALE_TEST_DOCTOR_BLANK".to_string()));
    assert!(names.windows(2).all(|pair| pair[0] < pair[1]));
    assert!(!human.contains(sentinel));
}

#[test]
fn permissions_report_surfaces_unreachable_rule_warnings() {
    let dir = tempfile::tempdir().expect("tempdir");
    let config_path = dir.path().join("config.toml");
    let permissions_path = dir.path().join("permissions.toml");
    std::fs::write(
        &permissions_path,
        r#"
[[rules]]
action = "allow"
tool = "write"

[[rules]]
action = "allow"
tool = "bash"
path = "src/**"

[[rules]]
action = "allow"
tool = "read_file"
path = "src/**"
"#,
    )
    .expect("write permissions");

    let report = DoctorPermissionsReport::inspect(&config_path);

    assert_eq!(
        report.path.canonicalize().expect("canonical report path"),
        permissions_path
            .canonicalize()
            .expect("canonical permissions path")
    );
    assert!(report.present);
    assert_eq!(report.rule_count, 3);
    assert_eq!(report.error, None);
    assert_eq!(report.warnings.len(), 2);
    assert_eq!(report.warnings[0].rule_index, 1);
    assert_eq!(report.warnings[0].tool, "write");
    assert!(
        report.warnings[0].message.contains("write_file"),
        "{}",
        report.warnings[0].message
    );
    assert_eq!(report.warnings[1].rule_index, 2);
    assert_eq!(report.warnings[1].tool, "bash");
    assert!(
        report.warnings[1].message.contains("bash"),
        "{}",
        report.warnings[1].message
    );

    let human = permissions_human_lines(&report).join("\n");
    assert!(human.contains("rule #1 (write)"), "{human}");
    assert!(human.contains("rule #2 (bash)"), "{human}");
    let attention = permissions_short_attention(&report).expect("short attention");
    assert!(attention.contains("2 unreachable rule(s)"), "{attention}");

    let json = serde_json::to_value(&report).expect("serialize permissions report");
    assert_eq!(json["present"], true);
    assert_eq!(json["rule_count"], 3);
    assert_eq!(json["warnings"].as_array().map(Vec::len), Some(2));
    assert_eq!(json["warnings"][0]["rule_index"], 1);
    assert_eq!(json["warnings"][0]["tool"], "write");
    assert_eq!(json["warnings"][1]["rule_index"], 2);
    assert_eq!(json["warnings"][1]["tool"], "bash");
    assert!(json.get("error").is_none());
}

#[test]
fn permissions_report_is_read_only_when_file_is_missing() {
    let dir = tempfile::tempdir().expect("tempdir");
    let config_path = dir.path().join("nested").join("config.toml");

    let report = DoctorPermissionsReport::inspect(&config_path);

    assert!(!report.present);
    assert_eq!(report.rule_count, 0);
    assert!(report.warnings.is_empty());
    assert_eq!(report.error, None);
    assert!(permissions_human_lines(&report).is_empty());
    assert_eq!(permissions_short_attention(&report), None);
    assert!(!report.path.exists());
    assert!(!dir.path().join("nested").exists());
}
