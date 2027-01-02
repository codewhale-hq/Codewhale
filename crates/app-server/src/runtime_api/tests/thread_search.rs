use super::*;
use codewhale_runtime::config::SearchProvider;

#[tokio::test]
#[allow(clippy::await_holding_lock)]
async fn thread_search_provider_follows_one_native_thread_without_writing_preferences() -> Result<()>
{
    let _lock = lock_test_env();
    let _env: Vec<EnvVarGuard> = SEARCH_CONSENT_ENV.map(EnvVarGuard::remove).into();
    let dir = tempfile::tempdir()?;
    let home = dir.path().join("home");
    fs::create_dir_all(&home)?;
    let _home = EnvVarGuard::set("CODEWHALE_HOME", &home);
    let file = home.join("config.toml");
    let initial = "[search]\nprovider = 'firecrawl'\nthird_party = 'off'\n";
    fs::write(&file, initial)?;
    let token = "local-thread-search-fixture";
    let root = dir.path().join("server");
    let mut config = Config::default().with_legacy_root(
        Some("runtime-api-test-key".into()),
        Some("http://127.0.0.1:1/v1".into()),
    );
    config.search.get_or_insert_with(Default::default).provider = Some(SearchProvider::Firecrawl);
    let (addr, manager, server) = spawn_test_server_with_root_token_mobile_workspace_and_overrides(
        root.clone(),
        root.join("sessions"),
        Some(token.into()),
        false,
        root.join("workspace"),
        TestServerOverrides {
            config_path: Some(file.clone()),
            config: Some(config),
            ..Default::default()
        },
    )
    .await?
    .context("loopback listener required for thread search proof")?;
    let client = codewhale_release::tls::reqwest_client();
    let info: Value = client
        .get(format!("http://{addr}/v1/runtime/info"))
        .bearer_auth(token)
        .send()
        .await?
        .error_for_status()?
        .json()
        .await?;
    assert_eq!(info["capabilities"]["thread_search_provider"], true);
    assert_eq!(info["capabilities"]["search_explicit_ask"], true);
    let first = manager.create_thread(Default::default()).await?.id;
    let second = manager.create_thread(Default::default()).await?.id;
    let route = |id: &str| format!("http://{addr}/v1/threads/{id}/search-provider");
    let read = |id: &str| client.get(route(id)).bearer_auth(token);
    let select = |provider: &str| {
        client
            .put(route(&first))
            .bearer_auth(token)
            .json(&json!({"provider":provider}))
    };
    let selected = select("bing")
        .send()
        .await?
        .error_for_status()?
        .json::<Value>()
        .await?;
    assert_eq!(selected, json!({"session_search_provider":"bing"}));
    assert_eq!(
        read(&first)
            .send()
            .await?
            .error_for_status()?
            .json::<Value>()
            .await?,
        selected
    );
    assert_eq!(
        read(&second)
            .send()
            .await?
            .error_for_status()?
            .json::<Value>()
            .await?,
        json!({"session_search_provider":null})
    );
    assert_eq!(
        read("thr_missing").send().await?.status(),
        StatusCode::NOT_FOUND
    );
    let mut one = install_mock_engine(&manager, &first).await;
    let mut two = install_mock_engine(&manager, &second).await;
    assert!(matches!(
        one.rx_op.try_recv()?,
        Op::SelectSearchProvider {
            provider: Some(SearchProvider::Bing),
            session_only: true
        }
    ));
    for value in ["unknown", "searxng"] {
        let response = select(value).send().await?;
        assert_eq!(response.status(), StatusCode::BAD_REQUEST);
        assert_eq!(
            response.json::<Value>().await?["error"]["code"],
            "invalid_search_provider"
        );
    }
    {
        let _controlled = EnvVarGuard::set("CODEWHALE_SEARCH_PROVIDER", "firecrawl");
        let response = select("duckduckgo").send().await?;
        assert_eq!(response.status(), StatusCode::FORBIDDEN);
        assert_eq!(
            response.json::<Value>().await?["error"]["code"],
            "search_provider_controlled"
        );
    }
    manager
        .set_active_turn_for_test(&first, Some("turn_active"))
        .await?;
    assert_eq!(
        select("duckduckgo").send().await?.status(),
        StatusCode::CONFLICT
    );
    assert_eq!(
        read(&first)
            .send()
            .await?
            .error_for_status()?
            .json::<Value>()
            .await?,
        selected
    );
    manager.set_active_turn_for_test(&first, None).await?;
    let automatic = select("any")
        .send()
        .await?
        .error_for_status()?
        .json::<Value>()
        .await?;
    assert_eq!(automatic, json!({"session_search_provider":"any"}));
    assert!(matches!(
        one.rx_op.try_recv()?,
        Op::SelectSearchProvider {
            provider: None,
            session_only: true
        }
    ));
    assert_eq!(fs::read_to_string(&file)?, initial);
    let changed = "[search]\nprovider = 'duckduckgo'\nthird_party = 'off'\n";
    fs::write(&file, changed)?;
    let reset: Value = client
        .delete(route(&first))
        .bearer_auth(token)
        .send()
        .await?
        .error_for_status()?
        .json()
        .await?;
    assert_eq!(reset, json!({"session_search_provider":null}));
    assert!(matches!(
        one.rx_op.try_recv()?,
        Op::SelectSearchProvider {
            provider: Some(SearchProvider::DuckDuckGo),
            session_only: false
        }
    ));
    assert!(one.rx_op.try_recv().is_err());
    assert!(two.rx_op.try_recv().is_err());
    assert_eq!(fs::read_to_string(&file)?, changed);
    server.abort();
    Ok(())
}

#[tokio::test]
#[allow(clippy::await_holding_lock)]
async fn thread_search_selection_requires_an_owner_and_ask_survives_a_pin() -> Result<()> {
    let _lock = lock_test_env();
    let _env: Vec<EnvVarGuard> = SEARCH_CONSENT_ENV.map(EnvVarGuard::remove).into();
    let dir = tempfile::tempdir()?;
    let _home = EnvVarGuard::set("CODEWHALE_HOME", dir.path());
    let file = dir.path().join("config.toml");
    let _key = EnvVarGuard::set("DEEPSEEK_API_KEY", "runtime-api-test-key");
    let contents = "[search]\nprovider = 'bing'\n";
    fs::write(&file, contents)?;
    let (addr, manager, server) = spawn_test_server_with_config_path(file.clone())
        .await?
        .context("loopback listener required for explicit Ask proof")?;
    let client = codewhale_release::tls::reqwest_client();
    let thread = manager.create_thread(Default::default()).await?;
    let url = format!("http://{addr}/v1/threads/{}/search-provider", thread.id);
    for request in [
        client.put(&url).json(&json!({"provider":"any"})),
        client.delete(&url),
    ] {
        let response = request.send().await?;
        assert_eq!(response.status(), StatusCode::FORBIDDEN);
        assert_eq!(
            response.json::<Value>().await?["error"]["code"],
            "owner_required"
        );
    }
    assert_eq!(fs::read_to_string(&file)?, contents);
    let (status, _) = post_set_config(&client, &addr, "search_provider", "duckduckgo", false).await;
    assert_eq!(status, StatusCode::OK);
    let selection: Value = client
        .get(&url)
        .send()
        .await?
        .error_for_status()?
        .json()
        .await?;
    assert_eq!(selection, json!({"session_search_provider":null}));
    assert_eq!(fs::read_to_string(&file)?, contents);
    for (value, expected, source) in [("ask", "ask", "config"), ("reset", "on", "implied")] {
        let (status, body) =
            post_set_config(&client, &addr, "search_third_party", value, true).await;
        assert_eq!(status, StatusCode::OK, "{body}");
        let saved = get_config(&client, &addr).await;
        assert_eq!(saved["saved_search_provider"], "bing");
        assert_eq!(saved["search_third_party"], expected);
        assert_eq!(saved["search_third_party_source"], source);
    }
    server.abort();
    Ok(())
}
