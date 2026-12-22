use super::*;

#[tokio::test]
async fn reload_config_reads_from_config_path_and_updates_in_memory_state() -> Result<()> {
    // Fix #2 + reload behavior: This test proves that reload reads from the
    // `--config` path (not default discovery) and actually updates the
    // in-memory state visible to GET /v1/config.
    //
    // If Fix #2 is reverted (reload uses Config::load(None, None) instead of
    // state.config_path), the reload will read an empty/default config and
    // the persisted value will NOT appear in GET /v1/config → test fails.
    let root =
        std::env::temp_dir().join(format!("codewhale-config-reload-path-{}", Uuid::new_v4()));
    fs::create_dir_all(&root)?;
    let config_file = root.join("custom-config.toml");
    fs::write(&config_file, "# initial\n")?;

    let Some((addr, _runtime_threads, handle)) =
        spawn_test_server_with_config_path(config_file.clone()).await?
    else {
        return Ok(());
    };
    let client = codewhale_release::tls::reqwest_client();

    // Step 1: Record initial model value (should be the default, since
    // Config::default() has default_text_model = None).
    let before = get_config(&client, &addr).await;
    let initial_model = before["model"].as_str().unwrap_or_default().to_string();
    assert!(
        !initial_model.is_empty(),
        "initial model should not be empty"
    );
    // The initial subagents_max_depth should be DEFAULT_SPAWN_DEPTH (3)
    // since Config::default() has no subagents config.
    let initial_depth = before["subagents_max_depth"]
        .as_u64()
        .expect("subagents_max_depth should be a number");
    assert_eq!(
        initial_depth,
        u64::from(codewhale_protocol::fleet::DEFAULT_SPAWN_DEPTH),
        "initial subagents_max_depth should be DEFAULT_SPAWN_DEPTH"
    );

    // Step 2: Persist a new model value to the config file.
    // set_config must NOT mutate in-memory state (by design — the caller
    // must call /v1/config/reload to apply changes).
    // Use a valid DeepSeek model ID so Config::validate() doesn't reject
    // the reloaded config.
    let test_model = "deepseek-v4-flash";
    let (status, body) = post_set_config(&client, &addr, "model", test_model, true).await;
    assert_eq!(
        status,
        StatusCode::OK,
        "set_config should succeed, body: {body}"
    );

    // Step 3: Verify in-memory state is NOT mutated by set_config alone.
    let after_set = get_config(&client, &addr).await;
    assert_eq!(
        after_set["model"].as_str().unwrap_or_default(),
        initial_model,
        "set_config must NOT update in-memory state before reload"
    );

    // Step 4: Also persist subagents_max_depth = 5 (below ceiling of 8).
    let (status, body) = post_set_config(&client, &addr, "subagents_max_depth", "5", true).await;
    assert_eq!(status, StatusCode::OK, "body: {body}");

    // Step 5: Reload — this must read from config_file (not default discovery).
    let reload_resp = client
        .post(format!("http://{addr}/v1/config/reload"))
        .send()
        .await?;
    assert_eq!(reload_resp.status(), StatusCode::OK);

    // Step 6: Verify in-memory state IS now updated after reload.
    let after_reload = get_config(&client, &addr).await;

    // Model should reflect the persisted value.
    assert_eq!(
        after_reload["model"].as_str().unwrap_or_default(),
        test_model,
        "after reload, model should be the persisted value — \
         if this fails, reload is not reading from config_path"
    );

    // subagents_max_depth should reflect the persisted value (5).
    assert_eq!(
        after_reload["subagents_max_depth"].as_u64(),
        Some(5),
        "after reload, subagents_max_depth should be 5"
    );

    handle.abort();
    Ok(())
}

#[tokio::test]
async fn reloads_keep_the_saved_thinking_level() -> Result<()> {
    let _env = lock_test_env();
    let dir = tempfile::tempdir()?;
    let _home = EnvVarGuard::set("CODEWHALE_HOME", dir.path());
    let config_file = dir.path().join("config.toml");
    let _config = EnvVarGuard::set("CODEWHALE_CONFIG_PATH", &config_file);
    let settings_file = dir.path().join("settings.toml");
    fs::write(&config_file, "reasoning_effort = \"max\"\n")?;
    fs::write(&settings_file, "reasoning_effort = \"low\"\n")?;
    let Some((addr, _runtime_threads, handle)) =
        spawn_test_server_with_config_path(config_file.clone()).await?
    else {
        return Ok(());
    };
    let client = codewhale_release::tls::reqwest_client();
    let reload = || async {
        client
            .post(format!("http://{addr}/v1/config/reload"))
            .send()
            .await?
            .error_for_status()
    };

    reload().await?;
    assert_eq!(get_config(&client, &addr).await["reasoning_effort"], "low");

    let (status, body) = post_set_config(&client, &addr, "reasoning_effort", "high", true).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    reload().await?;
    assert_eq!(get_config(&client, &addr).await["reasoning_effort"], "high");
    assert!(fs::read_to_string(&settings_file)?.contains("reasoning_effort = \"high\""));

    fs::remove_file(&settings_file)?;
    let (status, body) = post_set_config(&client, &addr, "reasoning_effort", "medium", true).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    reload().await?;
    assert_eq!(
        get_config(&client, &addr).await["reasoning_effort"],
        "medium"
    );
    assert!(!settings_file.exists());

    handle.abort();
    Ok(())
}
