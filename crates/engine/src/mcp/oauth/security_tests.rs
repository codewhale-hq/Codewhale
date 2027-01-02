#[test]
fn stored_resource_metadata_is_only_a_path_on_the_bound_server() {
    use super::authorization::stored_metadata_challenge;
    let base = "https://resource.example:8443/mcp?version=one";
    assert_eq!(stored_metadata_challenge(base, None).unwrap(), None);
    assert_eq!(
        stored_metadata_challenge(base, Some("/tenant/docs%20team"))
            .unwrap()
            .as_deref(),
        Some(r#"Bearer resource_metadata="https://resource.example:8443/tenant/docs%20team""#)
    );
    for path in [
        "",
        "relative",
        "//other.example/metadata",
        "https://other.example/metadata",
        "/x?value=discard",
        "/x#anchor",
        "/../other",
        "/x\r\n",
        "/\"",
    ] {
        assert!(
            stored_metadata_challenge(base, Some(path)).is_err(),
            "{path:?}"
        );
    }
    assert!(stored_metadata_challenge(base, Some(&format!("/{}", "a".repeat(2048)))).is_err());
}

#[test]
fn oauth_endpoints_must_be_https_or_loopback_without_credentials_or_fragment() {
    for allowed in [
        "https://auth.example/authorize",
        "http://127.0.0.1:8080/token",
        "http://127.9.8.7/register",
        "http://[::1]:9000/authorize",
        "http://localhost:3000/token",
        "http://localhost./token",
    ] {
        assert!(super::oauth_endpoint_allowed(allowed), "{allowed}");
    }
    for rejected in [
        "http://auth.example/authorize",
        "http://192.0.2.1/token",
        "http://service.localhost/token",
        "ftp://auth.example/token",
        "javascript:alert(1)",
        "https://user:pass@auth.example/token",
        "https://auth.example/token#frag",
        "not a url",
        "",
    ] {
        assert!(!super::oauth_endpoint_allowed(rejected), "{rejected}");
    }
}

#[test]
fn browser_authorization_urls_must_be_clean() {
    assert_eq!(
        super::clean_browser_url("https://auth.example/authorize?prompt=consent")
            .expect("clean https URL"),
        "https://auth.example/authorize?prompt=consent"
    );
    assert!(super::clean_browser_url("http://127.0.0.1:8080/callback").is_ok());
    for rejected in [
        "",
        "http://auth.example/authorize",
        "javascript:alert(1)",
        "https://user:pass@auth.example/authorize",
        "https://auth.example/authorize#frag",
        "https://auth.example/authorize\n?x=1",
        "https://auth.example/authorize?x=a b",
    ] {
        assert!(super::clean_browser_url(rejected).is_err(), "{rejected:?}");
    }
}

#[tokio::test]
async fn oauth_discovery_rejects_public_http_endpoints() {
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    let _env = crate::test_support::lock_test_env();
    let _proxy = crate::test_support::EnvVarGuard::set("NO_PROXY", "*");
    codewhale_release::tls::ensure_rustls_crypto_provider();
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let task = tokio::spawn(async move {
        loop {
            let Ok((mut socket, _)) = listener.accept().await else {
                break;
            };
            let mut bytes = Vec::new();
            let mut buffer = [0u8; 2048];
            while let Ok(n) = socket.read(&mut buffer).await {
                if n == 0 {
                    break;
                }
                bytes.extend_from_slice(&buffer[..n]);
                if bytes.windows(4).any(|part| part == b"\r\n\r\n") {
                    break;
                }
            }
            let request = String::from_utf8_lossy(&bytes);
            let path = request.split_whitespace().nth(1).unwrap_or("");
            let body = if path == "/.well-known/oauth-authorization-server" {
                serde_json::json!({
                    "issuer": format!("http://{addr}"),
                    "authorization_endpoint": "http://auth.example/authorize",
                    "token_endpoint": format!("http://{addr}/token"),
                    "response_types_supported": ["code"]
                })
                .to_string()
            } else {
                String::new()
            };
            let status = if body.is_empty() {
                "404 Not Found"
            } else {
                "200 OK"
            };
            let response = format!(
                "HTTP/1.1 {status}\r\nContent-Type: application/json\r\nConnection: close\r\nContent-Length: {}\r\n\r\n{body}",
                body.len()
            );
            let _ = socket.write_all(response.as_bytes()).await;
        }
    });
    let url = format!("http://{addr}/mcp");
    let server: super::McpServerConfig =
        serde_json::from_value(serde_json::json!({"url": url})).unwrap();
    let client = super::oauth_http_client(&server, &url, None).unwrap();
    let error = super::discover_streamable_http_oauth_with_client(&url, client)
        .await
        .expect_err("public HTTP OAuth endpoints must be rejected");
    assert!(
        error.to_string().contains("authorization_endpoint"),
        "{error}"
    );
    task.abort();
}

#[test]
fn additional_scope_notice_preserves_only_bounded_scope_names() {
    use reqwest::header::{HeaderMap, HeaderValue, WWW_AUTHENTICATE};
    let url = reqwest::Url::parse("http://localhost:41001/mcp").unwrap();
    let mut headers = HeaderMap::new();
    let valid = HeaderValue::from_static(
        r#"Bearer scope="mcp:write tasks.read", error="insufficient_scope", error_description="sensitive text""#,
    );
    headers.insert(WWW_AUTHENTICATE, valid.clone());
    let notice = super::scope_challenge(&headers, &url).unwrap();
    assert!(notice.contains("[mcp:write tasks.read]"));
    assert!(!notice.contains("sensitive"));
    headers.append(WWW_AUTHENTICATE, valid);
    assert!(super::scope_challenge(&headers, &url).is_none());
    for invalid in [
        r#"Bearer scope="read", error="invalid_token""#,
        r#"Bearer scope="--flag", error="insufficient_scope""#,
        r#"Bearer error="insufficient_scope""#,
        r#"Basic scope="read", error="insufficient_scope""#,
        r#"Bearer scope="a,write", error="insufficient_scope""#,
    ] {
        headers.clear();
        headers.insert(WWW_AUTHENTICATE, HeaderValue::from_static(invalid));
        assert!(
            super::scope_challenge(&headers, &url).is_none(),
            "{invalid}"
        );
    }
}

#[tokio::test]
async fn one_time_client_secret_requires_an_operator_registration_before_network_access() {
    let mut server: super::McpServerConfig = serde_json::from_value(serde_json::json!({
        "url": "http://127.0.0.1:1/mcp",
        "oauth": { "client_id": "test" }
    }))
    .unwrap();
    for runtime in [false, true] {
        if runtime {
            server.runtime_added = true;
            server.oauth.as_mut().unwrap().issuer = Some("http://127.0.0.1:2".to_string());
        }
        let error = super::login_with_client_secret(
            "fixture",
            &server,
            None,
            None,
            None,
            None,
            "sensitive-input",
        )
        .await
        .unwrap_err();
        assert!(
            error
                .to_string()
                .contains("locally configured MCP client ID")
        );
        assert!(!format!("{error:#}").contains("sensitive-input"));
    }
}
