use super::*;

#[test]
fn provider_reasoning_metadata_keeps_exact_roster_levels_and_unknown_boundaries() {
    let _lock = codewhale_engine::test_support::lock_test_env();
    let root = tempfile::tempdir().unwrap();
    let canonical_home = root
        .path()
        .canonicalize()
        .expect("canonical private fixture home");
    let _codex_home =
        codewhale_engine::test_support::EnvVarGuard::set("CODEX_HOME", &canonical_home);
    let _home = codewhale_engine::test_support::EnvVarGuard::set("CODEWHALE_HOME", &canonical_home);
    let mut config = {
        let __cw_config_init_14_0 = Some("openai-codex".to_string());
        let mut __cw_config_init_14_value: Config = Config::default();
        __cw_config_init_14_value.provider = __cw_config_init_14_0;
        __cw_config_init_14_value
    };
    let access_token =
        codewhale_runtime::oauth::install_test_chatgpt_registration(&mut config).unwrap();
    codewhale_runtime::codex_model_roster::install_test_chatgpt_roster_with_metadata(
        &config,
        [
            (
                "gpt-6-astra",
                None,
                vec![
                    "low",
                    "medium",
                    "high",
                    "xhigh",
                    "max",
                    "ultra",
                    "unexpected-private-value",
                ],
            ),
            ("gpt-5.5", None, vec!["high", "xhigh"]),
            ("no-reasoning", Some(false), vec![]),
            ("optional-reasoning", None, vec!["none", "minimal", "low"]),
            ("no-effort-metadata", None, vec![]),
            ("unrecognized-efforts", None, vec!["future-value"]),
        ]
        .into_iter()
        .map(
            |(id, reasoning, efforts)| codewhale_runtime::codex_model_roster::CodexModelMetadata {
                id: id.into(),
                display_name: None,
                context_window: None,
                image_input: None,
                reasoning,
                efforts: efforts.into_iter().map(str::to_string).collect(),
            },
        )
        .collect(),
    )
    .unwrap();
    // Locate the one snapshot actually created by the account-scoped helper;
    // an external CODEX_HOME cache is not an account roster authority.
    let catalog_path = codewhale_runtime::catalog_cache::cache_path().unwrap();
    let snapshots: Vec<_> = fs::read_dir(catalog_path.parent().unwrap())
        .unwrap()
        .map(|entry| entry.unwrap().path())
        .filter(|path| {
            path.file_name()
                .and_then(|name| name.to_str())
                .is_some_and(|name| name.starts_with("chatgpt-plan-"))
        })
        .collect();
    assert_eq!(snapshots.len(), 1);
    let cache_path = &snapshots[0];
    let astra = provider_model_entry_for_api(
        &config,
        &(config).test_identity_for_kind(ProviderKind::OpenaiCodex),
        "gpt-6-astra".to_string(),
    );
    assert_eq!(
        astra.reasoning_effort,
        codewhale_config::route::CapabilityState::Supported
    );
    assert_eq!(
        astra.reasoning_effort_levels,
        ["low", "medium", "high", "xhigh", "max", "ultra"]
    );
    assert_eq!(astra.reasoning_effort_source, Some("chatgpt_plan_api"));
    // The relay preserves the same model facts without elevating them into
    // a tool-execution or account-entitlement receipt.
    let _token =
        codewhale_engine::test_support::EnvVarGuard::set("OPENAI_CODEX_ACCESS_TOKEN", "test-token");
    let _legacy = codewhale_engine::test_support::EnvVarGuard::remove("CODEX_ACCESS_TOKEN");
    let relay = runtime_chat_relay_catalog(&config, &"c".repeat(32)).unwrap();
    let relayed_astra = relay["providers"][0]["models"]
        .as_array()
        .unwrap()
        .iter()
        .find(|model| model["id"] == "gpt-6-astra")
        .unwrap();
    assert_eq!(relayed_astra["reasoningEffort"], "supported");
    assert_eq!(
        relayed_astra["reasoningEffortLevels"],
        json!(astra.reasoning_effort_levels)
    );
    assert_eq!(relayed_astra["reasoningEffortSource"], "chatgpt_plan_api");
    assert_eq!(relay["runtime"]["capabilities"]["tool_execution"], false);
    assert!(!relay.to_string().contains("test-token"));
    assert!(!relay.to_string().contains(&access_token));
    let older = provider_model_entry_for_api(
        &config,
        &(config).test_identity_for_kind(ProviderKind::OpenaiCodex),
        "gpt-5.5".to_string(),
    );
    assert_eq!(older.reasoning_effort_levels, ["high", "xhigh"]);
    let unsupported = provider_model_entry_for_api(
        &config,
        &(config).test_identity_for_kind(ProviderKind::OpenaiCodex),
        "no-reasoning".to_string(),
    );
    assert_eq!(
        unsupported.reasoning_effort,
        codewhale_config::route::CapabilityState::Unsupported
    );
    assert!(unsupported.reasoning_effort_levels.is_empty());
    let optional = provider_model_entry_for_api(
        &config,
        &(config).test_identity_for_kind(ProviderKind::OpenaiCodex),
        "optional-reasoning".to_string(),
    );
    assert_eq!(optional.reasoning_effort_levels, ["low"]);
    assert_eq!(
        optional.reasoning_effort,
        codewhale_config::route::CapabilityState::Supported
    );
    for id in ["no-effort-metadata", "unrecognized-efforts"] {
        let unknown = provider_model_entry_for_api(
            &config,
            &(config).test_identity_for_kind(ProviderKind::OpenaiCodex),
            id.to_string(),
        );
        assert_eq!(
            unknown.reasoning_effort,
            codewhale_config::route::CapabilityState::Unknown
        );
        assert!(unknown.reasoning_effort_levels.is_empty());
    }
    let missing = provider_model_entry_for_api(
        &config,
        &(config).test_identity_for_kind(ProviderKind::OpenaiCodex),
        "unknown-model".to_string(),
    );
    assert_eq!(
        missing.reasoning_effort,
        codewhale_config::route::CapabilityState::Unknown
    );
    assert!(missing.reasoning_effort_levels.is_empty());
    let mut custom = config.clone();
    custom
        .provider_config_for_mut(&custom.test_identity_for_kind(ProviderKind::OpenaiCodex))
        .unwrap()
        .base_url = Some("https://proxy.example.test/v1".to_string());
    let proxy = provider_model_entry_for_api(
        &custom,
        &(custom).test_identity_for_kind(ProviderKind::OpenaiCodex),
        "gpt-6-astra".to_string(),
    );
    assert_eq!(
        proxy.reasoning_effort,
        codewhale_config::route::CapabilityState::Unknown
    );
    assert!(proxy.reasoning_effort_levels.is_empty());
    let mut stale: Value = serde_json::from_slice(&fs::read(cache_path).unwrap()).unwrap();
    stale["fetched_at"] = json!(chrono::Utc::now() - chrono::Duration::hours(48));
    fs::write(cache_path, serde_json::to_vec(&stale).unwrap()).unwrap();
    let stale = provider_model_entry_for_api(
        &config,
        &(config).test_identity_for_kind(ProviderKind::OpenaiCodex),
        "gpt-6-astra".to_string(),
    );
    assert_eq!(
        stale.reasoning_effort,
        codewhale_config::route::CapabilityState::Supported
    );
    assert!(!stale.reasoning_effort_levels.is_empty());
    fs::remove_file(cache_path).unwrap();
    let absent = provider_model_entry_for_api(
        &config,
        &(config).test_identity_for_kind(ProviderKind::OpenaiCodex),
        "gpt-6-astra".to_string(),
    );
    assert_eq!(
        absent.reasoning_effort,
        codewhale_config::route::CapabilityState::Unknown
    );
    assert!(absent.reasoning_effort_levels.is_empty());
}

#[test]
fn disconnecting_chatgpt_removes_every_saved_sign_in() -> Result<()> {
    let _env_lock = codewhale_engine::test_support::lock_test_env();
    let tmp = tempfile::tempdir()?;
    let home = tmp.path().canonicalize()?;
    let _home = codewhale_engine::test_support::EnvVarGuard::set("CODEWHALE_HOME", &home);
    let mut signed_in = Config::default();
    codewhale_runtime::oauth::install_test_chatgpt_registration(&mut signed_in)?;
    let identity = signed_in.test_identity_for_kind(ProviderKind::OpenaiCodex);
    let generation = signed_in
        .provider_config_for(&identity)
        .and_then(|entry| entry.oauth_credential_generation.clone())
        .context("saved sign-in")?;
    let config_path = home.join("config.toml");
    let missing = format!(
        "chatgpt-auth-{}.json",
        "0".repeat(generation.len() - "chatgpt-auth-.json".len())
    );
    fs::write(
        &config_path,
        format!(
            "[providers.openai_codex]\nauth_mode = \"oauth\"\noauth_credential_generation = \"{missing}\"\n"
        ),
    )?;
    for (config, revoked) in [(signed_in, Some(false)), (Config::default(), None)] {
        let config = parking_lot::RwLock::new(config);
        assert!(matches!(
            super::super::secrets::disconnect_chatgpt(&config, Some(&config_path)),
            Ok(answer) if answer == revoked
        ));
        let live = config.read();
        let entry = live.provider_config_for(&identity);
        assert!(entry.is_none_or(|entry| {
            entry.oauth_credential_generation.is_none() && entry.auth_mode.is_none()
        }));
        let saved = fs::read_to_string(&config_path)?;
        assert!(!saved.contains("oauth_credential_generation"));
        assert!(!saved.contains("auth_mode"));
        assert_eq!(
            codewhale_config::with_xai_oauth_lifecycle_lock(|store| {
                store.read_to_string(&generation)
            })?,
            None
        );
    }
    Ok(())
}

#[tokio::test]
async fn deleting_the_chatgpt_key_reports_an_unconfirmed_sign_out_once() -> Result<()> {
    let _env_lock = codewhale_engine::test_support::lock_test_env();
    let tmp = tempfile::tempdir()?;
    let root = tmp.path().canonicalize()?;
    let home = root.join("cwhome");
    let workspace = root.join("workspace");
    fs::create_dir_all(&home)?;
    fs::create_dir_all(&workspace)?;
    let _home = codewhale_engine::test_support::EnvVarGuard::set("CODEWHALE_HOME", &home);
    let _backend =
        codewhale_engine::test_support::EnvVarGuard::set("CODEWHALE_SECRET_BACKEND", "file");
    let _offline =
        codewhale_engine::test_support::EnvVarGuard::set("CODEWHALE_DISABLE_CLOUD_FACTS", "1");
    let mut signed_in = Config::default();
    codewhale_runtime::oauth::install_test_chatgpt_registration(&mut signed_in)?;
    let identity = signed_in.test_identity_for_kind(ProviderKind::OpenaiCodex);
    let generation = signed_in
        .provider_config_for(&identity)
        .and_then(|entry| entry.oauth_credential_generation.clone())
        .context("saved sign-in")?;
    let (addr, _runtime_threads, handle) = spawn_test_server_with_root_token_mobile_workspace(
        root.join("runtime"),
        root.join("sessions"),
        Some("sign-out-token".to_string()),
        false,
        workspace,
    )
    .await?
    .context("sign-out test requires a loopback listener")?;
    let client = codewhale_release::tls::reqwest_client();
    for expected in [Some(false), None] {
        let receipt: Value = client
            .delete(format!("http://{addr}/v1/providers/openai-codex/key"))
            .bearer_auth("sign-out-token")
            .send()
            .await?
            .error_for_status()?
            .json()
            .await?;
        assert_eq!(receipt["cleared"], true);
        assert_eq!(receipt["credentialState"], "login_required");
        assert_eq!(
            receipt.get("remoteRevoked").and_then(Value::as_bool),
            expected,
            "{receipt}"
        );
        assert_eq!(
            codewhale_config::with_xai_oauth_lifecycle_lock(|store| {
                store.read_to_string(&generation)
            })?,
            None
        );
    }
    handle.abort();
    Ok(())
}
