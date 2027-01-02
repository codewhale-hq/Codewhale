use super::*;

#[test]
fn managed_image_choice_reports_the_saved_pin_and_the_effective_route() -> Result<()> {
    let _lock = lock_test_env();
    let _env: Vec<EnvVarGuard> = SEARCH_CONSENT_ENV.map(EnvVarGuard::remove).into();
    let root = tempfile::tempdir()?;
    let file = root.path().join("config.toml");
    let contents = "[search]\nimage_provider = 'duckduckgo_images'\n";
    fs::write(&file, contents)?;
    let mut config = Config::default();
    let search = config.search.get_or_insert_with(Default::default);
    search.image_provider = Some("deepseek_search".into());
    search.provider = Some(codewhale_runtime::config::SearchProvider::DeepSeek);
    search.api_key = Some("fixture-never-return-this".into());
    config.search_layer_outranks_document = true;

    let discovery = search_discovery::SearchDiscovery::read(&config, Some(&file));
    let body = serde_json::to_value(discovery)?;
    assert_eq!(body["saved_image_search_provider"], "duckduckgo_images");
    assert_eq!(body["image_search_provider"], "deepseek_search");
    let rows = body["image_search_setup_catalog"].as_array().unwrap();
    assert!(rows.iter().all(|row| row["editable"] == false));
    let paid = rows
        .iter()
        .find(|row| row["id"] == "deepseek_search")
        .unwrap();
    assert_eq!(paid["source"], "config");
    assert_eq!(paid["ready"], true);
    assert!(!body.to_string().contains("fixture-never-return-this"));
    assert_eq!(fs::read_to_string(file)?, contents);
    Ok(())
}

#[tokio::test]
#[allow(clippy::await_holding_lock)]
async fn get_config_tracks_image_routes_independently_without_disclosing_keys() -> Result<()> {
    let _lock = lock_test_env();
    let _env: Vec<EnvVarGuard> = SEARCH_CONSENT_ENV.map(EnvVarGuard::remove).into();
    let root = tempfile::tempdir()?;
    let file = root.path().join("config.toml");
    let web =
        "[search]\nprovider = 'tavily'\napi_key = 'tvly-fixture-web-only'\nthird_party = 'off'\n";
    fs::write(&file, web)?;
    let Some((addr, _, handle)) = spawn_test_server_with_config_path(file.clone()).await? else {
        return Ok(());
    };
    let client = codewhale_release::tls::reqwest_client();
    let initial = get_config(&client, &addr).await;
    assert_eq!(initial["search_provider"], "tavily");
    assert_eq!(initial["saved_search_provider"], "tavily");
    assert_eq!(initial["search_third_party"], "off");
    assert_eq!(initial["image_search_provider"], "duckduckgo_images");
    assert_eq!(
        initial.get("saved_image_search_provider"),
        Some(&Value::Null)
    );
    assert!(initial["search_setup_catalog"].is_array());
    let rows = initial["image_search_setup_catalog"].as_array().unwrap();
    let public = rows
        .iter()
        .find(|row| row["id"] == "duckduckgo_images")
        .unwrap();
    assert_eq!(public["ready"], true);
    assert_eq!(public["access"], "keyless");
    let paid = rows
        .iter()
        .find(|row| row["id"] == "deepseek_search")
        .unwrap();
    assert_eq!(paid["ready"], false);
    assert_eq!(paid["access"], "keyed");
    assert_eq!(paid["capabilities"], json!(["image"]));
    assert!(!initial.to_string().contains("tvly-fixture-web-only"));
    assert_eq!(fs::read_to_string(&file)?, web);

    fs::write(&file, format!("{web}image_provider = 'deepseek_search'\n"))?;
    let pinned = get_config(&client, &addr).await;
    assert_eq!(pinned["saved_image_search_provider"], "deepseek_search");
    assert_eq!(pinned["image_search_provider"], "deepseek_search");
    assert_eq!(
        pinned["image_search_setup_catalog"],
        initial["image_search_setup_catalog"]
    );
    assert_eq!(pinned["search_providers"], initial["search_providers"]);
    assert_eq!(pinned["search_third_party"], "off");

    let invalid = format!("{web}image_provider = 'private-unknown-value'\n");
    fs::write(&file, &invalid)?;
    let unknown = get_config(&client, &addr).await;
    handle.abort();
    assert_eq!(
        unknown.get("saved_image_search_provider"),
        Some(&Value::Null)
    );
    assert_eq!(unknown.get("image_search_provider"), Some(&Value::Null));
    assert!(!unknown.to_string().contains("private-unknown-value"));
    assert_eq!(fs::read_to_string(file)?, invalid);
    Ok(())
}

#[tokio::test]
#[allow(clippy::await_holding_lock)]
async fn changing_the_saved_web_route_drops_image_readiness_from_the_previous_key() -> Result<()> {
    let _lock = lock_test_env();
    let _env: Vec<EnvVarGuard> = SEARCH_CONSENT_ENV.map(EnvVarGuard::remove).into();
    let root = tempfile::tempdir()?;
    let file = root.path().join("config.toml");
    fs::write(
        &file,
        "[search]\nprovider = 'deepseek'\napi_key = 'fixture-old-web-key'\n",
    )?;
    let Some((addr, _, handle)) = spawn_test_server_with_config_path(file.clone()).await? else {
        return Ok(());
    };
    let client = codewhale_release::tls::reqwest_client();
    let ready = |body: &Value| {
        body["image_search_setup_catalog"]
            .as_array()
            .unwrap()
            .iter()
            .find(|row| row["id"] == "deepseek_search")
            .unwrap()["ready"]
            .as_bool()
            .unwrap()
    };
    let before = get_config(&client, &addr).await;
    assert!(ready(&before));
    assert!(!before.to_string().contains("fixture-old-web-key"));
    fs::write(&file, "[search]\nprovider = 'bing'\n")?;
    let after = get_config(&client, &addr).await;
    handle.abort();
    assert_eq!(after["search_provider"], "bing");
    assert!(!ready(&after));
    assert!(!after.to_string().contains("fixture-old-web-key"));
    Ok(())
}
