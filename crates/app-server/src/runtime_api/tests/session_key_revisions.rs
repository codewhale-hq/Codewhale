use super::*;

const FIRST: &str = "mrev_11111111111111111111111111111111";
const SECOND: &str = "mrev_22222222222222222222222222222222";
const KEY: &str = "fixture-session-key";
const ENDPOINT: &str = "https://api.deepseek.com/beta";
const TOKEN: &str = "session-revisions-token";

#[tokio::test]
async fn session_key_revisions_refused_reinstall_preserves_pending_browser_sign_in() -> Result<()> {
    let _env = lock_test_env();
    let tmp = tempfile::tempdir()?;
    let _home = EnvVarGuard::set("CODEWHALE_HOME", tmp.path().join("home"));
    let (state_tx, state_rx) = oneshot::channel();
    let (addr, _, _handle) = spawn_test_server_with_root_token_mobile_workspace_and_overrides(
        tmp.path().join("runtime"),
        tmp.path().join("sessions"),
        Some(TOKEN.to_string()),
        false,
        tmp.path().join("workspace"),
        TestServerOverrides {
            state_handle: Some(state_tx),
            ..TestServerOverrides::default()
        },
    )
    .await?
    .context("session revision test requires a loopback listener")?;
    let state = state_rx.await?;
    let client = codewhale_release::tls::reqwest_client();
    for (provider, id) in [
        (ProviderKind::Anthropic, "anthropic"),
        (ProviderKind::Orcarouter, "orcarouter"),
    ] {
        let url = format!("http://{addr}/v1/providers/{id}");
        let attempt = format!("{id}-pending");
        secrets::register_pending_connect_for_test(&state, provider, &attempt);
        client
            .post(format!("{url}/key/revoke"))
            .bearer_auth(TOKEN)
            .json(&json!({"source_revision": FIRST}))
            .send()
            .await?
            .error_for_status()?;
        let put = |revision| {
            client
                .put(format!("{url}/key"))
                .bearer_auth(TOKEN)
                .json(&json!({"key": KEY, "scope": "session", "source_revision": revision}))
        };
        let status = || {
            client
                .get(format!("{url}/connect/{attempt}"))
                .bearer_auth(TOKEN)
        };
        assert_eq!(put(FIRST).send().await?.status(), StatusCode::CONFLICT);
        assert_eq!(
            status()
                .send()
                .await?
                .error_for_status()?
                .json::<Value>()
                .await?["status"],
            "waiting"
        );
        put(SECOND).send().await?.error_for_status()?;
        assert_eq!(
            status()
                .send()
                .await?
                .error_for_status()?
                .json::<Value>()
                .await?["status"],
            "cancelled"
        );
    }
    Ok(())
}

#[tokio::test]
async fn session_key_revisions_gate_admission_and_revoke_live_keys() -> Result<()> {
    let _env = lock_test_env();
    let tmp = tempfile::tempdir()?;
    let _home = EnvVarGuard::set("CODEWHALE_HOME", tmp.path().join("home"));
    let config_path = tmp.path().join("config.toml");
    let initial_config = format!("[providers.deepseek]\nbase_url = \"{ENDPOINT}\"\n");
    fs::write(&config_path, &initial_config)?;
    let mut config = Config::default();
    config.provider = Some("deepseek".to_string());
    config.session_provider_keys_only = true;
    let identity = config
        .active_provider_identity()
        .map_err(anyhow::Error::msg)?;
    config.set_provider_base_url_override(&identity, Some(ENDPOINT.to_string()))?;
    let (addr, runtime, _handle) =
        spawn_test_server_with_root_token_mobile_workspace_and_overrides(
            tmp.path().join("runtime"),
            tmp.path().join("sessions"),
            Some(TOKEN.to_string()),
            false,
            tmp.path().join("workspace"),
            TestServerOverrides {
                config: Some(config),
                config_path: Some(config_path.clone()),
                ..TestServerOverrides::default()
            },
        )
        .await?
        .context("session revision test requires a loopback listener")?;
    let snapshot = runtime.read_config().clone();
    let client = codewhale_release::tls::reqwest_client();
    let url = format!("http://{addr}/v1/providers/deepseek/key");
    let inspect = || client.get(format!("{url}/revision")).bearer_auth(TOKEN);
    let revoke = |revision: &str| {
        client
            .post(format!("{url}/revoke"))
            .bearer_auth(TOKEN)
            .json(&json!({"source_revision": revision}))
    };
    let put = |revision: &str, endpoint: &str| {
        client.put(&url).bearer_auth(TOKEN)
            .json(&json!({"key": KEY, "scope": "session", "expected_base_url": endpoint, "source_revision": revision}))
    };

    assert_eq!(
        client.get(format!("{url}/revision")).send().await?.status(),
        StatusCode::UNAUTHORIZED
    );
    assert_eq!(
        client
            .post(format!("{url}/revoke"))
            .json(&json!({"source_revision": FIRST}))
            .send()
            .await?
            .status(),
        StatusCode::UNAUTHORIZED
    );
    assert_eq!(
        inspect()
            .send()
            .await?
            .error_for_status()?
            .json::<Value>()
            .await?,
        json!({
            "provider": "deepseek", "scope": "session", "backend": "memory",
            "session_key_revisions": true, "source_revision": null, "selected_billing_route": null
        })
    );
    assert_eq!(
        put("invalid", ENDPOINT).send().await?.status(),
        StatusCode::BAD_REQUEST
    );
    assert_eq!(
        revoke("invalid").send().await?.status(),
        StatusCode::BAD_REQUEST
    );
    assert_eq!(
        put(FIRST, "https://api.deepseek.com/v1")
            .send()
            .await?
            .status(),
        StatusCode::CONFLICT
    );
    assert_eq!(snapshot.session_provider_api_key(&identity), None);
    assert_eq!(
        put(FIRST, ENDPOINT)
            .send()
            .await?
            .error_for_status()?
            .json::<Value>()
            .await?,
        json!({
            "provider": "deepseek", "scope": "session", "backend": "memory", "stored": false,
            "credentialState": "configured", "source_revision": FIRST,
        })
    );
    assert_eq!(
        snapshot.session_provider_api_key(&identity).as_deref(),
        Some(KEY)
    );
    assert_eq!(
        inspect()
            .send()
            .await?
            .error_for_status()?
            .json::<Value>()
            .await?["source_revision"],
        FIRST
    );

    assert_eq!(
        revoke(SECOND)
            .send()
            .await?
            .error_for_status()?
            .json::<Value>()
            .await?,
        json!({
            "provider": "deepseek", "scope": "session", "backend": "memory",
            "source_revision": SECOND, "revoked": true, "cleared": false
        })
    );
    assert_eq!(
        put(SECOND, ENDPOINT).send().await?.status(),
        StatusCode::CONFLICT
    );
    assert_eq!(
        inspect()
            .send()
            .await?
            .error_for_status()?
            .json::<Value>()
            .await?["source_revision"],
        FIRST
    );

    assert_eq!(
        revoke(FIRST)
            .send()
            .await?
            .error_for_status()?
            .json::<Value>()
            .await?,
        json!({
            "provider": "deepseek", "scope": "session", "backend": "memory",
            "source_revision": FIRST, "revoked": true, "cleared": true
        })
    );
    assert_eq!(snapshot.session_provider_api_key(&identity), None);
    assert!(
        inspect()
            .send()
            .await?
            .error_for_status()?
            .json::<Value>()
            .await?["source_revision"]
            .is_null()
    );
    assert_eq!(
        revoke(FIRST)
            .send()
            .await?
            .error_for_status()?
            .json::<Value>()
            .await?["cleared"],
        false
    );
    assert_eq!(
        put(FIRST, ENDPOINT).send().await?.status(),
        StatusCode::CONFLICT
    );
    assert_eq!(fs::read_to_string(config_path)?, initial_config);
    Ok(())
}

#[tokio::test]
async fn session_key_revisions_report_stepfun_billing_route_without_durable_writes() -> Result<()> {
    use codewhale_config::descriptors::defaults::DEFAULT_STEPFUN_PLAN_BASE_URL;

    let _env = lock_test_env();
    let tmp = tempfile::tempdir()?;
    let _home = EnvVarGuard::set("CODEWHALE_HOME", tmp.path().join("home"));
    let mut config = Config::default();
    config.session_provider_keys_only = true;
    let identity = config
        .builtin_provider_identity(ProviderKind::Stepfun)
        .map_err(anyhow::Error::msg)?;
    config.set_provider_base_url_override(
        &identity,
        Some(DEFAULT_STEPFUN_PLAN_BASE_URL.to_string()),
    )?;
    let (addr, _, _handle) = spawn_test_server_with_root_token_mobile_workspace_and_overrides(
        tmp.path().join("runtime"),
        tmp.path().join("sessions"),
        Some(TOKEN.to_string()),
        false,
        tmp.path().join("workspace"),
        TestServerOverrides {
            config: Some(config),
            ..TestServerOverrides::default()
        },
    )
    .await?
    .context("session revision test requires a loopback listener")?;
    let client = codewhale_release::tls::reqwest_client();
    let url = format!("http://{addr}/v1/providers/stepfun/key");
    let reply = client
        .get(format!("{url}/revision"))
        .bearer_auth(TOKEN)
        .send()
        .await?
        .error_for_status()?
        .json::<Value>()
        .await?;
    assert_eq!(reply["selected_billing_route"], "stepfun-plan");
    assert!(reply["source_revision"].is_null());
    let ordinary = client
        .put(&url)
        .bearer_auth(TOKEN)
        .json(&json!({"key": KEY, "scope": "session"}))
        .send()
        .await?
        .error_for_status()?
        .json::<Value>()
        .await?;
    assert!(ordinary.get("source_revision").is_none());
    let revoke = client
        .post(format!("{url}/revoke"))
        .bearer_auth(TOKEN)
        .json(&json!({"source_revision": FIRST}))
        .send()
        .await?
        .error_for_status()?
        .json::<Value>()
        .await?;
    assert_eq!(revoke["cleared"], false);
    Ok(())
}
