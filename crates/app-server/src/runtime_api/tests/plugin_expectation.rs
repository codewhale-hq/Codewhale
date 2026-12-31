use super::*;

async fn plugin_detail(client: &reqwest::Client, base: &str) -> Result<serde_json::Value> {
    Ok(client
        .get(format!("{base}/demo"))
        .send()
        .await?
        .error_for_status()?
        .json()
        .await?)
}

async fn change_plugin(
    client: &reqwest::Client,
    base: &str,
    action: &str,
    body: serde_json::Value,
) -> Result<reqwest::Response> {
    let request = if action == "uninstall" {
        client.delete(format!("{base}/demo"))
    } else {
        client.post(format!("{base}/demo/{action}"))
    };
    Ok(request.json(&body).send().await?)
}

fn with_expectation(
    mut body: serde_json::Value,
    expected: &serde_json::Value,
) -> serde_json::Value {
    for (key, value) in expected.as_object().into_iter().flatten() {
        body[key.as_str()] = value.clone();
    }
    body
}

#[tokio::test]
async fn plugin_changes_apply_only_to_the_installation_the_caller_reviewed() -> Result<()> {
    let tmp = tempfile::tempdir()?;
    let root = tmp.path().join("runtime");
    let workspace = tmp.path().join("ws");
    fs::create_dir_all(&root)?;
    let source = write_plugin_source_bundle(tmp.path(), "demo")?;
    let Some((addr, handle)) = spawn_plugin_api_server(root, workspace).await? else {
        return Ok(());
    };
    let client = codewhale_release::tls::reqwest_client();
    let base = format!("http://{addr}/v1/apps/plugins");
    client
        .post(format!("{base}/install"))
        .json(&json!({ "source": format!("path:{}", source.display()) }))
        .send()
        .await?
        .error_for_status()?;

    let reviewed = plugin_detail(&client, &base).await?;
    let content_hash = reviewed["content_hash"].as_str().unwrap().to_string();
    let generation = reviewed["state_generation"].as_u64().unwrap();
    let token = reviewed["review"]["token"].as_str().unwrap().to_string();

    for action in [
        "trust",
        "enable",
        "disable",
        "restage",
        "revoke",
        "update",
        "uninstall",
    ] {
        for stale in [
            json!({ "expected_content_hash": "0".repeat(64) }),
            json!({ "expected_state_generation": generation + 1 }),
        ] {
            let body = with_expectation(json!({ "token": token }), &stale);
            let response = change_plugin(&client, &base, action, body).await?;
            assert_eq!(response.status(), StatusCode::CONFLICT, "{action} {stale}");
            let error: serde_json::Value = response.json().await?;
            assert_eq!(error["error"]["code"], "plugin_changed", "{action} {stale}");
        }
    }
    let untouched = plugin_detail(&client, &base).await?;
    assert_eq!(untouched["content_hash"], content_hash);
    assert_eq!(untouched["state_generation"], generation);
    assert_eq!(untouched["trust_status"], "not-reviewed");
    assert_eq!(untouched["enabled"], false);

    let current = json!({
        "expected_content_hash": content_hash,
        "expected_state_generation": generation,
    });
    let trusted: serde_json::Value = change_plugin(
        &client,
        &base,
        "trust",
        with_expectation(json!({ "token": token }), &current),
    )
    .await?
    .error_for_status()?
    .json()
    .await?;
    assert_eq!(trusted["action"], "trusted");

    let reviewed = plugin_detail(&client, &base).await?;
    let trusted_generation = reviewed["state_generation"].as_u64().unwrap();
    assert_ne!(trusted_generation, generation);
    let enabled: serde_json::Value = change_plugin(
        &client,
        &base,
        "enable",
        json!({
            "expected_content_hash": content_hash,
            "expected_state_generation": trusted_generation,
        }),
    )
    .await?
    .error_for_status()?
    .json()
    .await?;
    assert_eq!(enabled["state"], "active");

    for action in ["disable", "revoke"] {
        let response = change_plugin(
            &client,
            &base,
            action,
            json!({ "expected_state_generation": trusted_generation }),
        )
        .await?;
        assert_eq!(response.status(), StatusCode::CONFLICT, "{action}");
        let error: serde_json::Value = response.json().await?;
        assert_eq!(error["error"]["code"], "plugin_changed", "{action}");
    }
    let active = plugin_detail(&client, &base).await?;
    assert_eq!(active["enabled"], true);
    assert_eq!(active["trust_status"], "trusted");

    let enabled_generation = active["state_generation"].as_u64().unwrap();
    let disabled: serde_json::Value = change_plugin(
        &client,
        &base,
        "disable",
        json!({ "expected_state_generation": enabled_generation }),
    )
    .await?
    .error_for_status()?
    .json()
    .await?;
    assert_eq!(disabled["state"], "disabled");

    let removed: serde_json::Value = change_plugin(
        &client,
        &base,
        "uninstall",
        json!({ "expected_content_hash": content_hash }),
    )
    .await?
    .error_for_status()?
    .json()
    .await?;
    assert_eq!(removed["outcome"], "uninstalled");

    handle.abort();
    Ok(())
}
