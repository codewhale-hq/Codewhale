use super::*;

#[tokio::test]
#[allow(clippy::await_holding_lock)]
async fn get_config_search_provider_reports_runtime_source() -> Result<()> {
    let _lock = lock_test_env();
    let _code = EnvVarGuard::remove("CODEWHALE_SEARCH_PROVIDER");
    let _legacy = EnvVarGuard::remove("DEEPSEEK_SEARCH_PROVIDER");
    let _tavily = EnvVarGuard::remove("TAVILY_API_KEY");

    let root = std::env::temp_dir().join(format!("codewhale-search-source-{}", Uuid::new_v4()));
    fs::create_dir_all(&root)?;
    let config_file = root.join("config.toml");
    fs::write(&config_file, "[search]\napi_key = \"tvly-autodetected\"\n")?;

    let Some((addr, _runtime_threads, handle)) =
        spawn_test_server_with_config_path(config_file).await?
    else {
        return Ok(());
    };
    let client = codewhale_release::tls::reqwest_client();
    let body: serde_json::Value = client
        .get(format!("http://{addr}/v1/config"))
        .send()
        .await
        .expect("GET /v1/config should not fail at transport level")
        .json()
        .await
        .expect("GET /v1/config should be JSON");
    handle.abort();

    assert_eq!(body["search_provider"], "tavily", "body: {body}");
    assert_eq!(
        body["search_provider_source"], "tavily key",
        "GET must publish the same source token doctor prints: {body}"
    );
    assert!(
        body.get("missing_key").is_none(),
        "missing-key is stdout-only: {body}"
    );
    Ok(())
}

#[tokio::test]
#[allow(clippy::await_holding_lock)]
async fn set_config_search_provider_persist_skips_firecrawl_default_round_trip() -> Result<()> {
    let _lock = lock_test_env();
    let _code = EnvVarGuard::remove("CODEWHALE_SEARCH_PROVIDER");
    let _legacy = EnvVarGuard::remove("DEEPSEEK_SEARCH_PROVIDER");
    let _tavily = EnvVarGuard::remove("TAVILY_API_KEY");

    let root = std::env::temp_dir().join(format!("codewhale-search-persist-{}", Uuid::new_v4()));
    fs::create_dir_all(&root)?;
    let config_file = root.join("config.toml");
    fs::write(&config_file, "# initial\n")?;

    let Some((addr, _runtime_threads, handle)) =
        spawn_test_server_with_config_path(config_file.clone()).await?
    else {
        return Ok(());
    };
    let client = codewhale_release::tls::reqwest_client();

    // GET returns `firecrawl`; saving it back must NOT write a pin, because
    // `provider = "firecrawl"` would flip source Default -> Config and then
    // block a later Tavily key.
    let (status, body) =
        post_set_config(&client, &addr, "search_provider", "firecrawl", true).await;
    assert_eq!(status, StatusCode::OK, "body: {body}");
    assert_eq!(body["persisted"], false, "body: {body}");
    let contents = fs::read_to_string(&config_file)?;
    assert!(
        !contents.contains("provider"),
        "round-tripping the resolved default must not pin it: {contents}"
    );

    let explicit: Value = client
        .post(format!("http://{addr}/v1/config"))
        .json(&json!({"key":"search_provider","value":"firecrawl","pin":true,"persist":true}))
        .send()
        .await?
        .json()
        .await?;
    assert_eq!(explicit["persisted"], true);
    let saved = get_config_json(&client, &addr).await;
    assert_eq!(saved["saved_search_provider"], "firecrawl");
    assert_eq!(saved["search_third_party"], "ask");

    // An explicit *change* still persists.
    let (status, body) = post_set_config(&client, &addr, "search_provider", "bocha", true).await;
    assert_eq!(status, StatusCode::OK, "body: {body}");
    assert_eq!(body["persisted"], true, "body: {body}");
    let contents = fs::read_to_string(&config_file)?;
    assert!(
        contents.contains("provider = \"bocha\""),
        "an explicit provider change must persist: {contents}"
    );

    handle.abort();
    Ok(())
}
