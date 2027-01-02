use super::*;
use wiremock::matchers::{method, path};
use wiremock::{Mock, MockServer, ResponseTemplate};

fn row<'a>(listing: &'a Value, id: &str) -> Option<&'a Value> {
    listing["connections"]
        .as_array()?
        .iter()
        .find(|row| row["id"] == id)
}

#[tokio::test]
async fn the_catalog_route_answers_from_the_held_copy_and_names_configured_servers() -> Result<()> {
    let _env = lock_test_env();
    let service = MockServer::start().await;
    let dir = tempfile::tempdir()?;
    let home = dir.path().join("home");
    let root = dir.path().join("server");
    let workspace = dir.path().join("workspace");
    for folder in [&home, &root, &workspace] {
        fs::create_dir_all(folder)?;
    }
    let _home = EnvVarGuard::set("CODEWHALE_HOME", &home);
    let _service = EnvVarGuard::set("CODEWHALE_CLOUD_API_BASE", service.uri());
    let _proxy = EnvVarGuard::set("NO_PROXY", "*");
    let _switches = [
        "CI",
        "CONTINUOUS_INTEGRATION",
        "GITHUB_ACTIONS",
        "DO_NOT_TRACK",
        "CODEWHALE_DISABLE_MODELS_DEV_FETCH",
    ]
    .map(EnvVarGuard::remove);
    let shipped = codewhale_engine::mcp::connector_catalog::held()
        .catalog
        .connections
        .swap_remove(0);
    let tracker = "https://mcp.tracker.example/mcp";
    Mock::given(method("GET"))
        .and(path("/api/connectors/catalog"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "schema": 1, "revision": "a".repeat(64),
            "source": {"repository": "https://example.com/marketplace", "commit": "b".repeat(40)},
            "connections": [{
                "id": "tracker", "name": "Tracker", "url": tracker, "auth": "oauth",
                "status": "needs-sign-in", "category": "dev", "summary": "Issues.",
                "docs": "https://docs.tracker.example/", "featured": true
            }],
            "withheld": [shipped.id]
        })))
        .expect(1)
        .mount(&service)
        .await;
    fs::write(
        root.join("mcp.json"),
        json!({"servers": {
            "mine": {"url": shipped.url},
            "tracker-work": {"url": tracker}
        }})
        .to_string(),
    )?;
    let (addr, _, handle) = spawn_test_server_with_root_token_mobile_workspace(
        root,
        dir.path().join("sessions"),
        None,
        false,
        workspace,
    )
    .await?
    .context("loopback runtime server required")?;
    let client = codewhale_release::tls::reqwest_client();
    let url = format!("http://{addr}/v1/apps/mcp/catalog");
    let read = async || -> Result<Value> {
        let answer = mcp_test_success(client.get(&url).send().await?).await?;
        Ok(answer.json().await?)
    };

    let first = read().await?;
    assert_eq!(first["origin"], "bundled");
    assert_eq!(first["refreshing"], true, "the list is not made to wait");
    let bundled = row(&first, &shipped.id).context("bundled entry")?;
    assert_eq!(bundled["configured"], true);
    assert_eq!(bundled["servers"], json!(["mine"]));
    assert_eq!(bundled["url"], shipped.url);
    assert!(row(&first, "tracker").is_none());

    let deadline = std::time::Instant::now() + ci_scaled(Duration::from_secs(10));
    let second = loop {
        let listing = read().await?;
        if listing["origin"] == "service" {
            break listing;
        }
        if std::time::Instant::now() > deadline {
            bail!("the refreshed list never arrived: {listing}");
        }
        sleep(Duration::from_millis(20)).await;
    };
    assert_eq!(second["refreshing"], false);
    assert!(second["confirmedAt"].is_string());
    assert_eq!(second["withheld"], json!([shipped.id]));
    assert!(row(&second, &shipped.id).is_none());
    let tracker_row = row(&second, "tracker").context("served entry")?;
    assert_eq!(tracker_row["status"], "needs-sign-in");
    assert_eq!(tracker_row["servers"], json!(["tracker-work"]));

    assert_eq!(
        client.post(&url).send().await?.status(),
        StatusCode::METHOD_NOT_ALLOWED,
        "a client that probes for the route finds it"
    );
    handle.abort();
    Ok(())
}
