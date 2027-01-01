use super::setup_state::*;
use crate::*;
use std::fs;
use tempfile::TempDir;

fn prepare_env(tmp: &TempDir) -> (crate::test_support::EnvVarGuard, PathBuf) {
    let codewhale_home = tmp.path().join(".codewhale");
    fs::create_dir_all(&codewhale_home).expect("codewhale home");
    (
        crate::test_support::EnvVarGuard::set("CODEWHALE_HOME", codewhale_home.as_os_str()),
        codewhale_home,
    )
}

fn provider_step(report: &serde_json::Value) -> &serde_json::Value {
    report["steps"]
        .as_array()
        .expect("steps array")
        .iter()
        .find(|step| step["step"] == "provider_model")
        .expect("provider/model step")
}

#[test]
fn doctor_setup_consistency_flags_missing_user_constitution() {
    let _guard = crate::test_support::lock_test_env();
    let tmp = TempDir::new().expect("tempdir");
    let (_home_guard, _codewhale_home) = prepare_env(&tmp);
    let _key = crate::test_support::EnvVarGuard::remove("DEEPSEEK_API_KEY");
    let _source = crate::test_support::EnvVarGuard::remove("DEEPSEEK_API_KEY_SOURCE");
    let workspace = tmp.path().join("workspace");
    fs::create_dir_all(&workspace).expect("workspace");

    let state = codewhale_config::SetupState {
        constitution_source: codewhale_config::ConstitutionSource::UserGlobal,
        ..Default::default()
    };
    state.save().expect("persist setup state");

    let report = doctor_setup_report_json(&Config::default(), &workspace);

    assert_eq!(report["source"], "persisted");
    assert_eq!(report["consistency"]["status"], "inconsistent");
    let issues = report["consistency"]["issues"].to_string();
    assert!(
        issues.contains("setup_state_points_at_missing_user_constitution"),
        "{issues}"
    );
}

#[test]
fn doctor_setup_consistency_flags_stale_temp_files() {
    let _guard = crate::test_support::lock_test_env();
    let tmp = TempDir::new().expect("tempdir");
    let (_home_guard, codewhale_home) = prepare_env(&tmp);
    let _key = crate::test_support::EnvVarGuard::remove("DEEPSEEK_API_KEY");
    let _source = crate::test_support::EnvVarGuard::remove("DEEPSEEK_API_KEY_SOURCE");
    let workspace = tmp.path().join("workspace");
    fs::create_dir_all(&workspace).expect("workspace");
    fs::write(codewhale_home.join(".tmpAbC123"), b"orphaned atomic write")
        .expect("stale temp file");

    let report = doctor_setup_report_json(&Config::default(), &workspace);

    assert_eq!(report["consistency"]["status"], "inconsistent");
    let issues = report["consistency"]["issues"].to_string();
    assert!(
        issues.contains("stale_setup_temp_files_in_codewhale_home"),
        "{issues}"
    );
}

#[test]
fn doctor_setup_consistency_ignores_the_user_own_tmp_named_logs() {
    // The verdict is about a staged write that never landed, not about
    // every file whose name starts with `.tmp`. User scratch logs such as
    // `.tmp-build-release.log` carry an extension and are none of its
    // business; flagging them made a clean home report as half-applied.
    let _guard = crate::test_support::lock_test_env();
    let tmp = TempDir::new().expect("tempdir");
    let (_home_guard, codewhale_home) = prepare_env(&tmp);
    let _key = crate::test_support::EnvVarGuard::remove("DEEPSEEK_API_KEY");
    let _source = crate::test_support::EnvVarGuard::remove("DEEPSEEK_API_KEY_SOURCE");
    let workspace = tmp.path().join("workspace");
    fs::create_dir_all(&workspace).expect("workspace");
    fs::write(codewhale_home.join(".tmp-build-release.log"), b"user log").expect("user log");
    fs::write(codewhale_home.join(".tmp-wt-clippy.log"), b"user log").expect("user log");

    let report = doctor_setup_report_json(&Config::default(), &workspace);

    assert_eq!(report["consistency"]["status"], "consistent");
    let issues = report["consistency"]["issues"].to_string();
    assert!(
        !issues.contains("stale_setup_temp_files_in_codewhale_home"),
        "{issues}"
    );
}

#[test]
fn doctor_setup_consistency_reports_consistent_for_clean_home() {
    let _guard = crate::test_support::lock_test_env();
    let tmp = TempDir::new().expect("tempdir");
    let (_home_guard, _codewhale_home) = prepare_env(&tmp);
    let _key = crate::test_support::EnvVarGuard::remove("DEEPSEEK_API_KEY");
    let _source = crate::test_support::EnvVarGuard::remove("DEEPSEEK_API_KEY_SOURCE");
    let workspace = tmp.path().join("workspace");
    fs::create_dir_all(&workspace).expect("workspace");

    let report = doctor_setup_report_json(&Config::default(), &workspace);

    assert_eq!(report["consistency"]["status"], "consistent");
    assert_eq!(
        report["consistency"]["issues"]
            .as_array()
            .map(Vec::len)
            .unwrap_or_default(),
        0
    );
}

#[test]
fn doctor_setup_report_json_derives_state_without_sidecar() {
    let _guard = crate::test_support::lock_test_env();
    let tmp = TempDir::new().expect("tempdir");
    let (_home_guard, _codewhale_home) = prepare_env(&tmp);
    let _key = crate::test_support::EnvVarGuard::remove("DEEPSEEK_API_KEY");
    let _source = crate::test_support::EnvVarGuard::remove("DEEPSEEK_API_KEY_SOURCE");
    let workspace = tmp.path().join("workspace");
    fs::create_dir_all(&workspace).expect("workspace");

    let report = doctor_setup_report_json(&Config::default(), &workspace);

    assert_eq!(report["source"], "derived");
    assert_eq!(report["inherited"], true);
    assert_eq!(report["next_actions"]["constitution"], "/constitution");
    assert_eq!(report["next_actions"]["setup_report"], "/setup report");
    assert_eq!(
        report["next_actions"]["provider_model"],
        "/connect, /connect <name>, or /model"
    );
    assert_eq!(report["next_actions"]["runtime_posture"], "/config");
    assert_eq!(
        report["next_actions"]["operate_fleet"],
        "/setup fleet (readiness), /fleet setup (explicit profile authoring)"
    );
    assert_eq!(report["next_actions"]["hotbar"], "/setup hotbar");
    assert_eq!(report["next_actions"]["tools_mcp"], "/setup tools");
    assert_eq!(report["next_actions"]["remote_runtime"], "/setup remote");
    assert_eq!(report["next_actions"]["persistence"], "/setup persistence");
    assert_eq!(
        report["checkpoint_version"],
        codewhale_engine::prompts::CONSTITUTION_CHECKPOINT_VERSION
    );
    assert_eq!(report["update_ready"], false);
    assert_eq!(report["operate_ready"], false);
    assert_eq!(
        report["operate_fleet"]["concurrency"]["plan_limit_probed"],
        false
    );
    assert_eq!(
        report["operate_fleet"]["roster"]["readiness_rule"],
        "built-in starter roster or custom roster"
    );
    assert_eq!(report["provider_model"]["provider"]["id"], "deepseek");
    assert_eq!(report["provider_model"]["provider"]["display"], "DeepSeek");
    assert_eq!(
        report["provider_model"]["model"]["resolved"],
        codewhale_config::descriptors::defaults::DEFAULT_TEXT_MODEL
    );
    assert_eq!(
        report["provider_model"]["auth"]["source"],
        "secret_store_unprobed"
    );
    assert_eq!(
        report["provider_model"]["auth"]["availability"],
        "not_probed"
    );
    assert_eq!(
        report["provider_model"]["auth"]["credential_url"],
        "https://platform.deepseek.com"
    );
    assert_eq!(
        report["provider_model"]["auth"]["credential_mode"],
        "api_key"
    );
    assert_eq!(
        report["provider_model"]["auth"]["env_vars"][0],
        "DEEPSEEK_API_KEY"
    );
    assert_eq!(report["provider_model"]["health"]["live_validation"], false);
    assert_eq!(report["constitution"]["source"], "bundled");
    assert_eq!(report["constitution"]["autonomy_preference"], "unspecified");
    assert_eq!(report["runtime_posture"]["source"], "unset");
    assert_eq!(report["runtime_posture"]["default_mode"]["value"], "agent");
    assert_eq!(
        report["runtime_posture"]["approval_policy"]["value"],
        "on-request"
    );
    assert_eq!(report["runtime_posture"]["allow_shell"]["value"], true);
    assert_eq!(
        report["runtime_posture"]["sandbox_mode"]["value"],
        "mode-derived"
    );
    assert_eq!(
        report["runtime_posture"]["network_default"]["value"],
        "prompt"
    );
    assert_eq!(provider_step(&report)["status"], "needs_action");
}

#[test]
fn doctor_setup_provider_model_json_covers_cn_codex_and_local_matrix() {
    let _guard = crate::test_support::lock_test_env();
    let tmp = TempDir::new().expect("tempdir");
    let (_home_guard, _codewhale_home) = prepare_env(&tmp);
    let _home = crate::test_support::EnvVarGuard::set("HOME", tmp.path());
    let _userprofile = crate::test_support::EnvVarGuard::set("USERPROFILE", tmp.path());
    let _deepseek_key = crate::test_support::EnvVarGuard::remove("DEEPSEEK_API_KEY");
    let _deepseek_source = crate::test_support::EnvVarGuard::remove("DEEPSEEK_API_KEY_SOURCE");
    let _codex_key = crate::test_support::EnvVarGuard::remove("OPENAI_CODEX_ACCESS_TOKEN");
    let _codex_legacy_key = crate::test_support::EnvVarGuard::remove("CODEX_ACCESS_TOKEN");
    let codex_auth_path = tmp.path().join("external-codex-auth.json");
    let codex_auth_raw = serde_json::json!({
        "tokens": {
            "access_token": crate::test_support::future_test_jwt("doctor"),
            "account_id": "acct-doctor-read-only",
            "refresh_token": "must-never-be-used",
            "unknown": {"preserve": true}
        }
    })
    .to_string();
    fs::write(&codex_auth_path, &codex_auth_raw).expect("Codex auth trap fixture");
    let _codex_auth =
        crate::test_support::EnvVarGuard::set("OPENAI_CODEX_AUTH_FILE", &codex_auth_path);
    let workspace = tmp.path().join("workspace");
    fs::create_dir_all(&workspace).expect("workspace");

    let cn_config = {
        let __cw_config_init_1_0 = Some("deepseek-cn".to_string());
        let mut __cw_config_init_1_value: Config = Config::default();
        __cw_config_init_1_value.provider = __cw_config_init_1_0;
        __cw_config_init_1_value
    };
    let cn_report = doctor_setup_report_json(&cn_config, &workspace);
    assert_eq!(cn_report["provider_model"]["provider"]["id"], "deepseek-cn");
    assert_eq!(
        cn_report["provider_model"]["provider"]["display"],
        "DeepSeek (legacy alias)"
    );
    assert_eq!(
        cn_report["provider_model"]["auth"]["env_vars"][0],
        "DEEPSEEK_API_KEY"
    );
    assert_eq!(
        cn_report["provider_model"]["auth"]["credential_url"],
        "https://platform.deepseek.com"
    );
    assert_eq!(cn_report["provider_model"]["auth"]["oauth_only"], false);
    assert_eq!(
        cn_report["provider_model"]["health"]["live_validation"],
        false
    );

    let codex_config = {
        let __cw_config_init_2_0 = Some("openai-codex".to_string());
        let mut __cw_config_init_2_value: Config = Config::default();
        __cw_config_init_2_value.provider = __cw_config_init_2_0;
        __cw_config_init_2_value
    };
    codewhale_runtime::external_credentials::reset_side_effect_trap();
    let codex_report = doctor_setup_report_json(&codex_config, &workspace);
    assert_eq!(
        codex_report["provider_model"]["provider"]["id"],
        codewhale_config::ProviderKind::OpenaiCodex.as_str()
    );
    assert!(codex_report["provider_model"]["auth"]["credential_url"].is_null());
    assert_eq!(
        codex_report["provider_model"]["auth"]["credential_mode"],
        "oauth"
    );
    assert_eq!(codex_report["provider_model"]["auth"]["oauth_only"], true);
    assert_eq!(
        codex_report["provider_model"]["health"]["next_action"],
        "/connect or /connect <name>"
    );
    assert_eq!(
        codewhale_runtime::external_credentials::side_effect_trap_counts(),
        (0, 0),
        "doctor must not stat or read external credentials without consent"
    );

    let mut consent = codewhale_config::ExternalCredentialConsentToml::read_only(
        codewhale_config::ProviderKind::OpenaiCodex,
        codewhale_config::ExternalCredentialSource::CodexCli,
        codex_auth_path.clone(),
    );
    let codex_read_only = {
        let __cw_config_init_3_0 = Some("openai-codex".to_string());
        let __cw_config_init_3_1 = Some(codewhale_runtime::config::ProvidersConfig {
            openai_codex: codewhale_runtime::config::ProviderConfig {
                auth_mode: Some("oauth".to_string()),
                external_credentials: Some(consent.clone()),
                ..Default::default()
            },
            ..Default::default()
        });
        let mut __cw_config_init_3_value: Config = Config::default();
        __cw_config_init_3_value.provider = __cw_config_init_3_0;
        __cw_config_init_3_value.providers = __cw_config_init_3_1;
        __cw_config_init_3_value
    };
    let changed_ambient_path = tmp.path().join("new-ambient-codex-auth.json");
    let _changed_codex_auth =
        crate::test_support::EnvVarGuard::set("OPENAI_CODEX_AUTH_FILE", &changed_ambient_path);
    codewhale_runtime::external_credentials::reset_side_effect_trap();
    let codex_read_only_report = doctor_setup_report_json(&codex_read_only, &workspace);
    assert_eq!(
        codex_read_only_report["provider_model"]["auth"]["present_or_local"],
        false
    );
    assert_eq!(
        codex_read_only_report["provider_model"]["auth"]["source"],
        "external_consent"
    );
    let status_json = doctor_external_credential_consent_json(&codex_read_only);
    let codex_status = status_json
        .as_array()
        .and_then(|rows| rows.first())
        .expect("Codex structural status");
    assert_eq!(codex_status["access"], "read_only");
    assert_eq!(codex_status["provider"], "openai-codex");
    assert_eq!(codex_status["source"], "codex_cli");
    assert_eq!(codex_status["route_state"], "active");
    assert_eq!(codex_status["ambient_path_changed"], true);
    assert!(
        codex_status["ambient_path_warning"]
            .as_str()
            .is_some_and(|warning| warning.contains("remains pinned"))
    );
    assert_eq!(
        codex_status["revoke_command"],
        "codewhale auth external-revoke --provider openai-codex"
    );
    let human = doctor_external_credential_consent_lines(&codex_read_only).join("\n");
    assert!(human.contains("path="), "{human}");
    assert!(human.contains("version=1"), "{human}");
    assert!(human.contains("no refresh, identity-provider or discovery requests"));
    assert!(human.contains("normal requests to the explicitly selected provider"));
    assert!(human.contains("consent remains pinned"), "{human}");
    assert!(
        human.contains(&codewhale_config::quote_os_path(&codex_auth_path)),
        "{human}"
    );
    assert!(!human.contains(&changed_ambient_path.display().to_string()));
    assert_eq!(
        codewhale_runtime::external_credentials::complete_side_effect_trap_counts(),
        (0, 0, 0, 0, 0),
        "doctor consent status is structural and must not inspect the file"
    );
    assert_eq!(
        fs::read_to_string(&codex_auth_path).expect("unchanged Codex auth fixture"),
        codex_auth_raw
    );

    consent.access = codewhale_config::ExternalCredentialAccess::Managed;
    let codex_managed = {
        let __cw_config_init_4_0 = Some("openai-codex".to_string());
        let __cw_config_init_4_1 = Some(codewhale_runtime::config::ProvidersConfig {
            openai_codex: codewhale_runtime::config::ProviderConfig {
                auth_mode: Some("oauth".to_string()),
                external_credentials: Some(consent),
                ..Default::default()
            },
            ..Default::default()
        });
        let mut __cw_config_init_4_value: Config = Config::default();
        __cw_config_init_4_value.provider = __cw_config_init_4_0;
        __cw_config_init_4_value.providers = __cw_config_init_4_1;
        __cw_config_init_4_value
    };
    codewhale_runtime::external_credentials::reset_side_effect_trap();
    let codex_managed_report = doctor_setup_report_json(&codex_managed, &workspace);
    assert_eq!(
        codex_managed_report["provider_model"]["auth"]["present_or_local"],
        false
    );
    assert_eq!(
        codewhale_runtime::external_credentials::side_effect_trap_counts(),
        (0, 0),
        "unsupported managed mode must fail before external I/O"
    );
    assert_eq!(
        fs::read_to_string(&codex_auth_path).expect("unchanged managed auth fixture"),
        codex_auth_raw
    );

    let local_config = {
        let __cw_config_init_5_0 = Some("ollama".to_string());
        let mut __cw_config_init_5_value: Config = Config::default();
        __cw_config_init_5_value.provider = __cw_config_init_5_0;
        __cw_config_init_5_value
    };
    let local_report = doctor_setup_report_json(&local_config, &workspace);
    assert_eq!(local_report["provider_model"]["provider"]["id"], "ollama");
    assert_eq!(
        local_report["provider_model"]["auth"]["present_or_local"],
        true
    );
    assert!(local_report["provider_model"]["auth"]["credential_url"].is_null());
    assert_eq!(
        local_report["provider_model"]["auth"]["credential_mode"],
        "local_optional"
    );
    assert_eq!(local_report["provider_model"]["auth"]["oauth_only"], false);
    assert_eq!(
        local_report["provider_model"]["health"]["next_action"],
        "/model"
    );

    let kimi_config = {
        let __cw_config_init_6_0 = Some("moonshot".to_string());
        let mut __cw_config_init_6_value: Config = Config::default();
        __cw_config_init_6_value.provider = __cw_config_init_6_0;
        __cw_config_init_6_value
    };
    let kimi_report = doctor_setup_report_json(&kimi_config, &workspace);
    assert_eq!(
        kimi_report["provider_model"]["auth"]["credential_url"],
        "https://platform.kimi.ai"
    );
    assert_eq!(
        kimi_report["provider_model"]["auth"]["credential_docs_url"],
        "https://platform.kimi.ai"
    );
    assert_eq!(
        kimi_report["provider_model"]["auth"]["credential_mode"],
        "api_key"
    );
    assert!(
        kimi_report["provider_model"]["auth"]["credential_guidance"]
            .as_str()
            .is_some_and(|guidance| guidance.contains("OAuth is not available"))
    );
}

#[test]
fn doctor_setup_report_json_uses_persisted_state() {
    let _guard = crate::test_support::lock_test_env();
    let tmp = TempDir::new().expect("tempdir");
    let (_home_guard, _codewhale_home) = prepare_env(&tmp);
    let workspace = tmp.path().join("workspace");
    fs::create_dir_all(&workspace).expect("workspace");
    let mut state = codewhale_config::SetupState::default();
    state.set_step(
        codewhale_config::SetupStep::Language,
        codewhale_config::StepEntry::new(
            codewhale_config::StepStatus::Verified,
            true,
            codewhale_engine::prompts::CONSTITUTION_CHECKPOINT_VERSION,
        ),
    );
    state.set_step(
        codewhale_config::SetupStep::ProviderModel,
        codewhale_config::StepEntry::new(
            codewhale_config::StepStatus::Verified,
            true,
            codewhale_engine::prompts::CONSTITUTION_CHECKPOINT_VERSION,
        )
        .with_result("deepseek/deepseek-chat"),
    );
    state.set_step(
        codewhale_config::SetupStep::TrustSandbox,
        codewhale_config::StepEntry::new(
            codewhale_config::StepStatus::Verified,
            true,
            codewhale_engine::prompts::CONSTITUTION_CHECKPOINT_VERSION,
        ),
    );
    state
        .complete_constitution_checkpoint(
            codewhale_engine::prompts::CONSTITUTION_CHECKPOINT_VERSION,
            codewhale_config::ConstitutionChoice::Bundled,
        )
        .set_step(
            codewhale_config::SetupStep::Constitution,
            codewhale_config::StepEntry::new(
                codewhale_config::StepStatus::Verified,
                true,
                codewhale_engine::prompts::CONSTITUTION_CHECKPOINT_VERSION,
            ),
        );
    state.runtime_posture_source = codewhale_config::RuntimePostureSource::Confirmed;
    state.save().expect("persist setup state");
    codewhale_config::UserConstitution {
        autonomy_preference: codewhale_config::AutonomyPreference::Balanced,
        ..Default::default()
    }
    .save()
    .expect("persist user constitution");
    let config = {
        let __cw_config_init_7_0 = Some("never".to_string());
        let __cw_config_init_7_1 = Some(false);
        let __cw_config_init_7_2 = Some("read-only".to_string());
        let __cw_config_init_7_3 = Some(codewhale_config::NetworkPolicyToml {
            default: "deny".to_string(),
            ..Default::default()
        });
        let mut __cw_config_init_7_value: Config = Config::default();
        __cw_config_init_7_value.approval_policy = __cw_config_init_7_0;
        __cw_config_init_7_value.allow_shell = __cw_config_init_7_1;
        __cw_config_init_7_value.sandbox_mode = __cw_config_init_7_2;
        __cw_config_init_7_value.network = __cw_config_init_7_3;
        __cw_config_init_7_value
    }
    .with_legacy_root(Some("TEST-STRUCTURAL-LITERAL".to_string()), None);

    let report = doctor_setup_report_json(&config, &workspace);

    assert_eq!(report["source"], "persisted");
    assert_eq!(report["first_run_ready"], true);
    assert_eq!(report["update_ready"], true);
    assert_eq!(report["operate_ready"], false);
    assert_eq!(report["constitution"]["choice"], "bundled");
    assert_eq!(
        report["constitution"]["checkpoint_completed_for"],
        codewhale_engine::prompts::CONSTITUTION_CHECKPOINT_VERSION
    );
    assert_eq!(report["constitution"]["autonomy_preference"], "inactive");
    assert_eq!(report["runtime_posture_source"], "confirmed");
    assert_eq!(report["runtime_posture"]["source"], "confirmed");
    assert_eq!(
        report["runtime_posture"]["approval_policy"]["value"],
        "never"
    );
    assert_eq!(
        report["runtime_posture"]["approval_policy"]["source"],
        "config"
    );
    assert_eq!(report["runtime_posture"]["allow_shell"]["value"], false);
    assert_eq!(report["runtime_posture"]["allow_shell"]["source"], "config");
    assert_eq!(
        report["runtime_posture"]["sandbox_mode"]["value"],
        "read-only"
    );
    assert_eq!(
        report["runtime_posture"]["sandbox_mode"]["source"],
        "config"
    );
    assert_eq!(
        report["runtime_posture"]["network_default"]["value"],
        "deny"
    );
    assert_eq!(
        report["runtime_posture"]["network_default"]["source"],
        "config"
    );
    assert_eq!(provider_step(&report)["result"], "deepseek/deepseek-chat");

    let unprobed_config = config.clone().with_legacy_root(
        Some(codewhale_config::API_KEYRING_SENTINEL.to_string()),
        None,
    );
    let unprobed_report = doctor_setup_report_json(&unprobed_config, &workspace);
    assert_eq!(unprobed_report["credential"]["ready"], false);
    assert_eq!(unprobed_report["credential"]["availability"], "not_probed");
    assert_eq!(unprobed_report["first_run_ready"], true);
    assert_eq!(unprobed_report["update_ready"], true);
}

#[test]
fn doctor_reports_settings_permission_posture_when_approval_policy_unset() {
    let _guard = crate::test_support::lock_test_env();
    let tmp = TempDir::new().expect("tempdir");
    let (_home_guard, codewhale_home) = prepare_env(&tmp);
    let workspace = tmp.path().join("workspace");
    fs::create_dir_all(&workspace).expect("workspace");
    fs::write(
        codewhale_home.join("settings.toml"),
        "permission_posture = \"full-access\"\n",
    )
    .expect("write settings.toml");

    let config = Config::default();
    assert!(config.approval_policy.is_none());

    let line = doctor_runtime_posture_line(&config, &workspace);
    assert!(
        line.contains("permission_posture=full-access (settings)"),
        "text doctor should report saved settings posture: {line}"
    );
    assert!(
        line.contains("approval_policy=on-request (default)"),
        "text doctor should keep unset config approval_policy default: {line}"
    );

    let report = doctor_setup_report_json(&config, &workspace);
    assert_eq!(
        report["runtime_posture"]["permission_posture"]["value"],
        "full-access"
    );
    assert_eq!(
        report["runtime_posture"]["permission_posture"]["source"],
        "settings"
    );
    assert_eq!(
        report["runtime_posture"]["approval_policy"]["value"],
        "on-request"
    );
    assert_eq!(
        report["runtime_posture"]["approval_policy"]["source"],
        "default"
    );
}

/// Doctor must distinguish a configured preference from current processor
/// consent, and accurately report the default and environment opt-outs.
#[test]
fn doctor_reports_resolved_telemetry_with_its_source() {
    let _guard = crate::test_support::lock_test_env();
    let tmp = TempDir::new().expect("tempdir");
    let (_home_guard, _codewhale_home) = prepare_env(&tmp);
    let _telemetry_env = crate::test_support::EnvVarGuard::remove("CODEWHALE_TELEMETRY");
    let _telemetry_alias_env = crate::test_support::EnvVarGuard::remove("DEEPSEEK_TELEMETRY");
    let _telemetry_floor = crate::test_support::EnvVarGuard::remove("CODEWHALE_TELEMETRY_FLOOR");
    let _telemetry_source = crate::test_support::EnvVarGuard::remove("CODEWHALE_TELEMETRY_SOURCE");
    let _tracking_env = crate::test_support::EnvVarGuard::remove("DO_NOT_TRACK");
    let workspace = tmp.path().join("workspace");
    fs::create_dir_all(&workspace).expect("workspace");

    // Nothing configured anywhere: the shipped default applies and is
    // named, in both the text line and the JSON posture section.
    let config = Config::default();
    assert!(config.telemetry.is_none());
    let line = doctor_runtime_posture_line(&config, &workspace);
    assert!(
        line.contains("telemetry=on (default)"),
        "doctor line should name the defaulted consent: {line}"
    );
    let report = doctor_setup_report_json(&config, &workspace);
    assert_eq!(report["runtime_posture"]["telemetry"]["value"], true);
    assert_eq!(report["runtime_posture"]["telemetry"]["source"], "default");

    let configured_on = {
        let __cw_config_init_9_0 = Some(true);
        let mut __cw_config_init_9_value: Config = Config::default();
        __cw_config_init_9_value.telemetry = __cw_config_init_9_0;
        __cw_config_init_9_value
    };
    assert_eq!(doctor_runtime_telemetry(&configured_on), (true, "config"));
    {
        let _opt_out = crate::test_support::EnvVarGuard::set("DO_NOT_TRACK", "1");
        assert_eq!(doctor_runtime_telemetry(&configured_on), (false, "env"));
    }
    let mut accepted = codewhale_config::SetupState::default();
    accepted.record_telemetry_notice("3", true);
    accepted.save().expect("old acceptance");
    assert_eq!(doctor_runtime_telemetry(&configured_on), (true, "config"));
    accepted.record_telemetry_notice(codewhale_config::TELEMETRY_NOTICE_VERSION, true);
    accepted.save().expect("current acceptance");
    assert_eq!(doctor_runtime_telemetry(&configured_on), (true, "config"));
    {
        let _env_on = crate::test_support::EnvVarGuard::set("CODEWHALE_TELEMETRY", "true");
        assert_eq!(doctor_runtime_telemetry(&Config::default()), (true, "env"));
    }

    // A persisted opt-out is reported as the config file's decision.
    let config = {
        let __cw_config_init_10_0 = Some(false);
        let mut __cw_config_init_10_value: Config = Config::default();
        __cw_config_init_10_value.telemetry = __cw_config_init_10_0;
        __cw_config_init_10_value
    };
    let line = doctor_runtime_posture_line(&config, &workspace);
    assert!(
        line.contains("telemetry=off (config)"),
        "doctor line should name the persisted opt-out: {line}"
    );
    let report = doctor_setup_report_json(&config, &workspace);
    assert_eq!(report["runtime_posture"]["telemetry"]["value"], false);
    assert_eq!(report["runtime_posture"]["telemetry"]["source"], "config");

    {
        let _handed_down = crate::test_support::EnvVarGuard::set("CODEWHALE_TELEMETRY", "false");
        let _floor = crate::test_support::EnvVarGuard::set("CODEWHALE_TELEMETRY_FLOOR", "0");
        let _source = crate::test_support::EnvVarGuard::set("CODEWHALE_TELEMETRY_SOURCE", "config");
        let line = doctor_runtime_posture_line(&config, &workspace);
        assert!(
            line.contains("telemetry=off (config)"),
            "a saved opt-out the dispatcher handed down is not the environment: {line}"
        );
        let report = doctor_setup_report_json(&config, &workspace);
        assert_eq!(report["runtime_posture"]["telemetry"]["source"], "config");
    }
    {
        let _by_hand = crate::test_support::EnvVarGuard::set("CODEWHALE_TELEMETRY", "0");
        let _floor = crate::test_support::EnvVarGuard::set("CODEWHALE_TELEMETRY_FLOOR", "1");
        let _source = crate::test_support::EnvVarGuard::set("CODEWHALE_TELEMETRY_SOURCE", "env");
        let line = doctor_runtime_posture_line(&config, &workspace);
        assert!(
            line.contains("telemetry=off (env)"),
            "a kill switch the person set is the environment: {line}"
        );
    }
}

#[test]
fn doctor_setup_report_json_fails_closed_without_operate_receipts() {
    let _guard = crate::test_support::lock_test_env();
    let tmp = TempDir::new().expect("tempdir");
    let (_home_guard, _codewhale_home) = prepare_env(&tmp);
    let workspace = tmp.path().join("workspace");
    fs::create_dir_all(&workspace).expect("workspace");
    let mut state = codewhale_config::SetupState::default();
    state.set_step(
        codewhale_config::SetupStep::Language,
        codewhale_config::StepEntry::new(
            codewhale_config::StepStatus::Verified,
            true,
            codewhale_engine::prompts::CONSTITUTION_CHECKPOINT_VERSION,
        ),
    );
    state.set_step(
        codewhale_config::SetupStep::ProviderModel,
        codewhale_config::StepEntry::new(
            codewhale_config::StepStatus::Verified,
            true,
            codewhale_engine::prompts::CONSTITUTION_CHECKPOINT_VERSION,
        ),
    );
    state.runtime_posture_source = codewhale_config::RuntimePostureSource::Confirmed;
    state.complete_constitution_checkpoint(
        codewhale_engine::prompts::CONSTITUTION_CHECKPOINT_VERSION,
        codewhale_config::ConstitutionChoice::Bundled,
    );
    state.set_step(
        codewhale_config::SetupStep::OperateFleet,
        codewhale_config::StepEntry::new(
            codewhale_config::StepStatus::Verified,
            false,
            codewhale_engine::prompts::CONSTITUTION_CHECKPOINT_VERSION,
        )
        .with_result(
            "provider=ready, runtime=ready, roster=ready, concurrency=plan limit not probed",
        ),
    );
    state.save().expect("persist setup state");

    let config =
        Config::default().with_legacy_root(Some("TEST-STRUCTURAL-LITERAL".to_string()), None);
    let report = doctor_setup_report_json(&config, &workspace);

    assert_eq!(report["first_run_ready"], true);
    assert_eq!(report["operate_ready"], false);
    assert_eq!(
        report["operate_fleet"]["concurrency"]["plan_limit_probed"],
        false
    );
    assert!(
        report["operate_fleet"]["roster"]["built_in"]
            .as_u64()
            .is_some_and(|count| count > 0)
    );
    let operate_step = report["steps"]
        .as_array()
        .expect("steps array")
        .iter()
        .find(|step| step["step"] == "operate_fleet")
        .expect("operate/fleet step");
    assert_eq!(operate_step["status"], "verified");
    assert!(
        operate_step["result"]
            .as_str()
            .is_some_and(|result| result.contains("plan limit not probed"))
    );
}
