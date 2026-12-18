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
            loop {
                let Ok(n) = socket.read(&mut buffer).await else {
                    break;
                };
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
