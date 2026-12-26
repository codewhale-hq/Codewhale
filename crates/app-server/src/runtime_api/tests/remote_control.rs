use super::*;

#[tokio::test]
async fn thread_remote_control_starts_off_and_only_the_host_token_can_change_it() -> Result<()> {
    let _env_lock = lock_test_env();
    let tmp = tempfile::tempdir()?;
    let _env = claude_org_test_env(&tmp, "http://127.0.0.1:1")?;
    let (addr, _threads, handle) =
        spawn_test_server_with_root_token_mobile_workspace_and_overrides(
            tmp.path().join("runtime"),
            tmp.path().join("sessions"),
            Some("host-token".to_string()),
            false,
            tmp.path().join("workspace"),
            TestServerOverrides::default(),
        )
        .await?
        .context("remote control test requires a loopback listener")?;
    let client = codewhale_release::tls::reqwest_client();
    let base = format!("http://{addr}");

    let info: Value = client
        .get(format!("{base}/v1/runtime/info"))
        .bearer_auth("host-token")
        .send()
        .await?
        .error_for_status()?
        .json()
        .await?;
    assert_eq!(info["capabilities"]["thread_remote_control"], true);

    let thread: Value = client
        .post(format!("{base}/v1/threads"))
        .bearer_auth("host-token")
        .json(&json!({}))
        .send()
        .await?
        .error_for_status()?
        .json()
        .await?;
    let route = format!(
        "{base}/v1/threads/{}/remote-control",
        thread["id"].as_str().context("thread id")?
    );

    let off = client.get(&route).bearer_auth("host-token").send().await?;
    assert_eq!(off.status(), StatusCode::OK);
    assert_eq!(
        off.headers()["cache-control"].to_str()?,
        "private, no-store"
    );
    assert_eq!(
        off.json::<Value>().await?,
        json!({"state": "off", "remoteApprovals": true})
    );

    assert_eq!(
        client.get(&route).send().await?.status(),
        StatusCode::UNAUTHORIZED
    );
    assert_eq!(
        client
            .put(&route)
            .json(&json!({"enabled": true}))
            .send()
            .await?
            .status(),
        StatusCode::UNAUTHORIZED
    );

    let signed_out: Value = client
        .put(&route)
        .bearer_auth("host-token")
        .json(&json!({"enabled": true}))
        .send()
        .await?
        .error_for_status()?
        .json()
        .await?;
    assert_eq!(
        signed_out,
        json!({"state": "signed_out", "remoteApprovals": true})
    );

    let disabled: Value = client
        .put(&route)
        .bearer_auth("host-token")
        .json(&json!({"enabled": false}))
        .send()
        .await?
        .error_for_status()?
        .json()
        .await?;
    assert_eq!(disabled, json!({"state": "off", "remoteApprovals": true}));

    for enabled in [false, true] {
        let changed: Value = client
            .put(&route)
            .bearer_auth("host-token")
            .json(&json!({"remoteApprovals": enabled}))
            .send()
            .await?
            .error_for_status()?
            .json()
            .await?;
        assert_eq!(changed, json!({"state":"off", "remoteApprovals":enabled}));
        let saved: Value = client
            .get(&route)
            .bearer_auth("host-token")
            .send()
            .await?
            .error_for_status()?
            .json()
            .await?;
        assert_eq!(saved, changed);
    }
    let ambiguous = client
        .put(&route)
        .bearer_auth("host-token")
        .json(&json!({"enabled":true,"remoteApprovals":false}))
        .send()
        .await?;
    assert!(ambiguous.status().is_client_error());
    let unknown = client
        .put(&route)
        .bearer_auth("host-token")
        .json(&json!({"enabled": true, "account": "someone"}))
        .send()
        .await?;
    assert!(unknown.status().is_client_error());
    let missing = client
        .get(format!("{base}/v1/threads/thr_missing/remote-control"))
        .bearer_auth("host-token")
        .send()
        .await?;
    assert_eq!(missing.status(), StatusCode::NOT_FOUND);
    handle.abort();
    Ok(())
}

#[tokio::test]
async fn the_computer_switch_starts_off_and_only_the_host_token_can_change_it() -> Result<()> {
    let _env_lock = lock_test_env();
    let tmp = tempfile::tempdir()?;
    let _env = claude_org_test_env(&tmp, "http://127.0.0.1:1")?;
    let folder = tmp.path().join("notes");
    std::fs::create_dir_all(&folder)?;
    let (addr, _threads, handle) =
        spawn_test_server_with_root_token_mobile_workspace_and_overrides(
            tmp.path().join("runtime"),
            tmp.path().join("sessions"),
            Some("host-token".to_string()),
            false,
            tmp.path().join("workspace"),
            TestServerOverrides::default(),
        )
        .await?
        .context("remote control test requires a loopback listener")?;
    let client = codewhale_release::tls::reqwest_client();
    let base = format!("http://{addr}");
    let route = format!("{base}/v1/remote-control/computer");

    let info: Value = client
        .get(format!("{base}/v1/runtime/info"))
        .bearer_auth("host-token")
        .send()
        .await?
        .error_for_status()?
        .json()
        .await?;
    assert_eq!(info["capabilities"]["computer_remote_control"], true);

    let off = client.get(&route).bearer_auth("host-token").send().await?;
    assert_eq!(off.status(), StatusCode::OK);
    assert_eq!(
        off.headers()["cache-control"].to_str()?,
        "private, no-store"
    );
    assert_eq!(
        off.json::<Value>().await?,
        json!({"enabled": false, "state": "off", "name": "", "folders": []})
    );
    for request in [
        client.get(&route),
        client.put(&route).json(&json!({"enabled": true})),
        client.post(format!("{route}/resume")),
        client.post(format!("{route}/sleep")),
    ] {
        assert_eq!(request.send().await?.status(), StatusCode::UNAUTHORIZED);
    }

    let refused = client
        .put(&route)
        .bearer_auth("host-token")
        .json(&json!({"folders": [tmp.path().join("missing")]}))
        .send()
        .await?;
    assert_eq!(refused.status(), StatusCode::BAD_REQUEST);

    let saved: Value = client
        .put(&route)
        .bearer_auth("host-token")
        .json(&json!({"enabled": true, "name": "Studio Mac", "folders": [folder]}))
        .send()
        .await?
        .error_for_status()?
        .json()
        .await?;
    assert_eq!(saved["state"], "signed_out");
    assert_eq!(saved["enabled"], false);
    assert_eq!(saved["name"], "Studio Mac");
    assert_eq!(saved["folders"][0]["name"], "notes");

    handle.abort();
    Ok(())
}
