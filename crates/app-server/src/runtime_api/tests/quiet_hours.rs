use super::*;

#[tokio::test]
async fn native_notification_settings_use_the_shared_profile_leaf_writer_and_reload() -> Result<()>
{
    let _env = lock_test_env();
    let temp = tempfile::tempdir()?;
    let path = temp.path().join("config.toml");
    let original = r#"# retained owner comment
[notifications]
threshold_secs = 55
quiet = true
sound = "off"
[profiles.desktop.notifications]
quiet = false # selected owner
sound = "off"
[profiles.other.notifications]
quiet = true
[future_plugin]
keep = "untouched"
"#;
    fs::write(&path, original)?;
    let (addr, _, handle) =
        spawn_test_server_with_config_path_and_profile(path.clone(), "desktop".into())
            .await?
            .expect("loopback Runtime must be available");
    let client = codewhale_release::tls::reqwest_client();
    let reload = || client.post(format!("http://{addr}/v1/config/reload"));
    assert_eq!(reload().send().await?.status(), StatusCode::OK);
    let before = get_config(&client, &addr).await;
    assert_eq!(before["notifications"].as_object().unwrap().len(), 20);
    assert_eq!(before["notifications"]["quiet_hours"], "off");
    assert_eq!(before["notifications"]["quiet"], "false");
    for persist in [false, true] {
        for (key, value) in [
            ("notifications.quiet", "maybe"),
            ("notifications.quiet_hours", "00:00-00:00"),
            ("notifications.typo", "true"),
            ("notifications.threshold_secs", "-1"),
            ("notifications.method", "macos"),
        ] {
            let (status, _) = post_set_config(&client, &addr, key, value, persist).await;
            assert_eq!(status, StatusCode::BAD_REQUEST, "{key}");
        }
    }
    assert_eq!(fs::read_to_string(&path)?, original);
    let (status, dry) =
        post_set_config(&client, &addr, "notifications.threshold", "0", false).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(dry["key"], "notifications.threshold_secs");
    assert_eq!(dry["persisted"], false);
    assert_eq!(fs::read_to_string(&path)?, original);
    let (status, saved) = post_set_config(&client, &addr, "notifications.quiet", "on", true).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(saved["value"], "true");
    assert_eq!(saved["persisted"], true);
    assert_eq!(saved["requires_reload"], true);
    assert_eq!(
        get_config(&client, &addr).await["notifications"]["quiet"],
        "false",
        "persist is not apply"
    );
    let text = fs::read_to_string(&path)?;
    assert!(text.contains("# retained owner comment") && text.contains("# selected owner"));
    let doc: toml::Value = toml::from_str(&text)?;
    assert_eq!(doc["notifications"]["quiet"].as_bool(), Some(true));
    assert_eq!(
        doc["profiles"]["desktop"]["notifications"]["quiet"].as_bool(),
        Some(true)
    );
    assert_eq!(
        doc["profiles"]["other"]["notifications"]["quiet"].as_bool(),
        Some(true)
    );
    assert_eq!(doc["future_plugin"]["keep"].as_str(), Some("untouched"));
    assert_eq!(reload().send().await?.status(), StatusCode::OK);
    assert_eq!(
        get_config(&client, &addr).await["notifications"]["quiet"],
        "true"
    );
    let row = |schema: serde_json::Value, key: &str| {
        schema["settings"]
            .as_array()
            .unwrap()
            .iter()
            .find(|r| r["key"] == key)
            .unwrap()
            .clone()
    };
    let schema = get_settings_schema(&client, &addr).await;
    assert_eq!(
        row(schema.clone(), "notifications.threshold_secs")["persisted"],
        false
    );
    assert_eq!(row(schema, "notifications.quiet_hours")["persisted"], false);
    for hours in ["22:00-07:00", "off"] {
        let (status, result) =
            post_set_config(&client, &addr, "notifications.quiet_hours", hours, true).await;
        assert_eq!(status, StatusCode::OK);
        assert_eq!(result["persisted"], true);
        assert_eq!(result["requires_reload"], true);
        assert_eq!(reload().send().await?.status(), StatusCode::OK);
        let saved = row(
            get_settings_schema(&client, &addr).await,
            "notifications.quiet_hours",
        );
        assert_eq!(saved["persisted"], true);
        assert_eq!(saved["value"], hours);
        let doc: toml::Value = toml::from_str(&fs::read_to_string(&path)?)?;
        assert_eq!(
            doc["profiles"]["desktop"]["notifications"]["quiet_hours"].as_str(),
            Some(hours)
        );
        assert!(doc["notifications"].get("quiet_hours").is_none());
    }
    handle.abort();
    Ok(())
}
