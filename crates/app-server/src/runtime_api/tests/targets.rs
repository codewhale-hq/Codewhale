use super::*;

#[tokio::test]
async fn targets_report_self_and_probe_remote_endpoints() -> Result<()> {
    let tmp = tempfile::tempdir()?;
    let workspace = tmp.path().join("workspace");
    fs::create_dir_all(&workspace)?;

    let (addr, _runtime_threads, handle) = spawn_test_server_with_root_token_mobile_workspace(
        tmp.path().join("runtime"),
        tmp.path().join("sessions"),
        Some("targets-token".to_string()),
        false,
        workspace,
    )
    .await?
    .context("targets test requires a loopback listener")?;
    let client = codewhale_release::tls::reqwest_client();
    let base = format!("http://{addr}");

    let status = client
        .get(format!("{base}/v1/targets"))
        .send()
        .await?
        .status();
    assert_eq!(status, StatusCode::UNAUTHORIZED);

    let targets: Value = client
        .get(format!("{base}/v1/targets"))
        .bearer_auth("targets-token")
        .send()
        .await?
        .error_for_status()?
        .json()
        .await?;
    let local = &targets["targets"][0];
    assert_eq!(local["kind"], "local");
    assert_eq!(local["current"], true);
    assert_eq!(local["service"], "codewhale-runtime-api");
    assert_eq!(local["auth_required"], true);
    assert_eq!(local["endpoint"], json!(base));
    // Control-plane-owned surfaces answer honestly instead of 404ing.
    assert_eq!(targets["ssh"]["supported"], false);
    assert_eq!(targets["ssh"]["owner"], "codewhale-control-plane");
    assert_eq!(targets["cloud"]["supported"], false);
    assert_eq!(targets["remote"]["supported"], true);

    let remote: Value = client
        .get(format!("{base}/v1/remote"))
        .bearer_auth("targets-token")
        .send()
        .await?
        .error_for_status()?
        .json()
        .await?;
    assert_eq!(remote["loopback_only"], true);
    assert_eq!(remote["auth_required"], true);
    assert_eq!(remote["port"], json!(addr.port()));

    // Loopback, link-local/metadata, unspecified, multicast, malformed,
    // non-http, and credentialed endpoints fail closed at 400.
    for endpoint in [
        base.as_str(),
        "http://127.0.0.1:1",
        "http://[::1]:7878",
        "http://localhost:7878",
        "http://169.254.169.254",
        "http://[fe80::1]:7878",
        "http://0.0.0.0:7878",
        "http://[::]:7878",
        "http://[64:ff9b::127.0.0.1]:7878",
        "http://[::ffff:0:127.0.0.1]:7878",
        "http://[2002:7f00:1::]:7878",
        "http://224.0.0.1:7878",
        "not-a-url",
        "ftp://example.com",
        "http://user:pass@192.168.1.5:7878",
    ] {
        let status = client
            .post(format!("{base}/v1/remote/connect"))
            .bearer_auth("targets-token")
            .json(&json!({"endpoint": endpoint}))
            .send()
            .await?
            .status();
        assert_eq!(status, StatusCode::BAD_REQUEST, "endpoint {endpoint}");
    }
    // A token field is an unknown field — never accepted for forwarding
    // (axum's JSON extractor answers deserialization failures with 422).
    let status = client
        .post(format!("{base}/v1/remote/connect"))
        .bearer_auth("targets-token")
        .json(&json!({"endpoint": base, "token": "x"}))
        .send()
        .await?
        .status();
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY);

    // Client-owned registry + control-plane-owned surfaces refuse writes.
    for (method, path) in [
        ("POST", "/v1/targets"),
        ("POST", "/v1/targets/switch"),
        ("POST", "/v1/ssh/connect"),
        ("POST", "/v1/cloud/attach"),
    ] {
        let status = client
            .request(method.parse()?, format!("{base}{path}"))
            .bearer_auth("targets-token")
            .json(&json!({}))
            .send()
            .await?
            .status();
        assert_eq!(status, StatusCode::NOT_IMPLEMENTED, "{method} {path}");
    }
    let ssh: Value = client
        .get(format!("{base}/v1/ssh"))
        .bearer_auth("targets-token")
        .send()
        .await?
        .error_for_status()?
        .json()
        .await?;
    assert_eq!(ssh["supported"], false);
    let cloud: Value = client
        .get(format!("{base}/v1/cloud"))
        .bearer_auth("targets-token")
        .send()
        .await?
        .error_for_status()?
        .json()
        .await?;
    assert_eq!(cloud["supported"], false);

    handle.abort();
    Ok(())
}
