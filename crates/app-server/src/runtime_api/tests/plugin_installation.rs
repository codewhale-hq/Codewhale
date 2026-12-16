use super::*;

#[tokio::test]
async fn plugin_lifecycle_over_http_installs_reviews_enables_and_uninstalls() -> Result<()> {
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

    // Empty inventory to start.
    let list: serde_json::Value = client
        .get(&base)
        .send()
        .await?
        .error_for_status()?
        .json()
        .await?;
    assert!(list["plugins"].as_array().is_some_and(Vec::is_empty));

    // Install from a local path: lands disabled and untrusted.
    let install: serde_json::Value = client
        .post(format!("{base}/install"))
        .json(&serde_json::json!({
            "source": format!("path:{}", source.display())
        }))
        .send()
        .await?
        .error_for_status()?
        .json()
        .await?;
    assert_eq!(install["outcome"], "installed");
    assert_eq!(install["name"], "demo");
    assert_eq!(install["plugin"]["state"], "disabled");
    assert_eq!(install["plugin"]["trust_status"], "not-reviewed");
    assert!(
        install["note"]
            .as_str()
            .is_some_and(|n| n.contains("untrusted")),
        "install note must route to review: {}",
        install["note"]
    );

    // Detail carries the structured review payload and token. The summary is
    // flattened into the detail object.
    let detail: serde_json::Value = client
        .get(format!("{base}/demo"))
        .send()
        .await?
        .error_for_status()?
        .json()
        .await?;
    assert_eq!(detail["inventory"]["skills"], 1);
    assert_eq!(detail["review"]["token"], {
        let summary = &detail;
        format!(
            "{}.{}",
            summary["content_hash"].as_str().unwrap(),
            summary["capability_hash"].as_str().unwrap()
        )
    });
    assert!(
        detail["review"]["capabilities"]
            .as_array()
            .is_some_and(|c| c.iter().any(|label| label == "skills"))
    );

    // Trust requires the exact review token.
    let wrong = client
        .post(format!("{base}/demo/trust"))
        .json(&serde_json::json!({"token": "not-the-token"}))
        .send()
        .await?;
    assert_eq!(wrong.status(), StatusCode::BAD_REQUEST);

    let token = detail["review"]["token"].as_str().unwrap().to_string();
    let trusted: serde_json::Value = client
        .post(format!("{base}/demo/trust"))
        .json(&serde_json::json!({"token": token}))
        .send()
        .await?
        .error_for_status()?
        .json()
        .await?;
    assert_eq!(trusted["action"], "trusted");
    assert_eq!(trusted["state"], "disabled");

    // Enable only works after trust; the bundle becomes active.
    let enabled: serde_json::Value = client
        .post(format!("{base}/demo/enable"))
        .send()
        .await?
        .error_for_status()?
        .json()
        .await?;
    assert_eq!(enabled["action"], "enabled");
    assert_eq!(enabled["state"], "active");

    let disabled: serde_json::Value = client
        .post(format!("{base}/demo/disable"))
        .send()
        .await?
        .error_for_status()?
        .json()
        .await?;
    assert_eq!(disabled["action"], "disabled");
    assert_eq!(disabled["state"], "disabled");

    // Uninstall removes it.
    let uninstalled: serde_json::Value = client
        .delete(format!("{base}/demo"))
        .send()
        .await?
        .error_for_status()?
        .json()
        .await?;
    assert_eq!(uninstalled["outcome"], "uninstalled");

    let list: serde_json::Value = client
        .get(&base)
        .send()
        .await?
        .error_for_status()?
        .json()
        .await?;
    assert!(list["plugins"].as_array().is_some_and(Vec::is_empty));

    handle.abort();
    Ok(())
}

#[tokio::test]
async fn plugin_detail_names_the_source_of_installed_plugins_only() -> Result<()> {
    let tmp = tempfile::tempdir()?;
    let root = tmp.path().join("runtime");
    let workspace = tmp.path().join("ws");
    fs::create_dir_all(&root)?;
    let source = write_plugin_source_bundle(tmp.path(), "demo")?;
    let project =
        write_plugin_source_bundle(&workspace.join(".codewhale").join("plugins"), "local")?;
    fs::write(
        project.join(".installed-from"),
        r#"{"spec":"github:codewhale-hq/codewhale-plugin-marketplace"}"#,
    )?;

    let Some((addr, handle)) = spawn_plugin_api_server(root, workspace).await? else {
        return Ok(());
    };
    let client = codewhale_release::tls::reqwest_client();
    let base = format!("http://{addr}/v1/apps/plugins");
    client
        .post(format!("{base}/install"))
        .json(&serde_json::json!({
            "source": format!("path:{}", source.display())
        }))
        .send()
        .await?
        .error_for_status()?;

    let installed: serde_json::Value = client
        .get(format!("{base}/demo"))
        .send()
        .await?
        .error_for_status()?
        .json()
        .await?;
    assert_eq!(installed["scope"], "user");
    assert!(
        installed["installed_from"]
            .as_str()
            .is_some_and(|from| from.starts_with("path:") && from.ends_with("demo")),
        "{}",
        installed["installed_from"]
    );

    let local: serde_json::Value = client
        .get(format!("{base}/local"))
        .send()
        .await?
        .error_for_status()?
        .json()
        .await?;
    assert_eq!(local["scope"], "workspace");
    assert!(
        local.get("installed_from").is_none(),
        "a project folder cannot name its own install source"
    );

    handle.abort();
    Ok(())
}
