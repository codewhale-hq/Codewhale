use super::*;
use std::sync::{Arc, Mutex};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpListener;

const ISSUER: &str = "https://auth.tracker.example";

fn callbacks() -> CallbackUris {
    CallbackUris {
        shared: "http://127.0.0.1:50123/callback".to_owned(),
        per_server: "http://127.0.0.1:50123/callback/abc".to_owned(),
    }
}

fn discovery(documents: bool, issuer: bool) -> McpOAuthDiscovery {
    McpOAuthDiscovery {
        client_id_metadata_documents: documents,
        issuer_in_response: issuer,
        ..Default::default()
    }
}

fn client(url: &str) -> McpHttpClient {
    codewhale_release::tls::ensure_rustls_crypto_provider();
    McpHttpClient::new(
        url,
        false,
        false,
        false,
        None,
        Duration::from_secs(1),
        Duration::from_secs(3),
    )
    .unwrap()
}

fn published() -> String {
    std::fs::read_to_string(
        std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../web/public/oauth/mcp-client.json"),
    )
    .unwrap()
}

fn document(client_id: &str, redirect_uris: &[&str]) -> String {
    serde_json::json!({"client_id": client_id, "redirect_uris": redirect_uris}).to_string()
}

fn configured(json: serde_json::Value) -> McpServerOAuthConfig {
    serde_json::from_value(json).unwrap()
}

async fn choose(
    oauth: Option<&McpServerOAuthConfig>,
    discovery: McpOAuthDiscovery,
    served: Option<String>,
) -> ClientChoice {
    choose_at("https://mcp.example.com/mcp", oauth, discovery, served)
        .await
        .unwrap()
}

async fn choose_at(
    server_url: &str,
    oauth: Option<&McpServerOAuthConfig>,
    discovery: McpOAuthDiscovery,
    served: Option<String>,
) -> Result<ClientChoice, UncheckedService> {
    DOCUMENT_FIXTURE
        .scope(
            served,
            choose_client(
                server_url,
                ISSUER,
                oauth,
                &discovery,
                &client(server_url),
                &callbacks(),
            ),
        )
        .await
}

fn hosted() -> ClientChoice {
    ClientChoice {
        metadata_url: Some(HOSTED_CLIENT_METADATA_URL.to_owned()),
        redirect_uri: callbacks().shared,
    }
}

fn registered(metadata_url: Option<&str>) -> ClientChoice {
    ClientChoice {
        metadata_url: metadata_url.map(str::to_owned),
        redirect_uri: callbacks().per_server,
    }
}

#[test]
fn the_published_document_names_itself_and_every_loopback_callback() {
    let body = published();
    let parsed = parse_document(HOSTED_CLIENT_METADATA_URL, body.as_bytes()).unwrap();
    for host in ["127.0.0.1", "localhost", "[::1]"] {
        assert!(lists_callback(
            &parsed.redirect_uris,
            &format!("http://{host}:50123/callback")
        ));
    }
    let raw: serde_json::Value = serde_json::from_str(&body).unwrap();
    assert_eq!(raw["application_type"], "native");
    assert_eq!(raw["token_endpoint_auth_method"], "none");
    assert_eq!(
        raw["grant_types"],
        serde_json::json!(["authorization_code", "refresh_token"])
    );
}

#[tokio::test]
async fn the_hosted_identity_needs_document_support_and_an_issuer_in_the_response() {
    let served = || Some(published());
    assert_eq!(
        choose(None, discovery(true, true), served()).await,
        hosted()
    );
    for (documents, issuer) in [(false, false), (false, true), (true, false)] {
        assert_eq!(
            choose(
                None,
                McpOAuthDiscovery {
                    dynamic_registration: true,
                    ..discovery(documents, issuer)
                },
                served()
            )
            .await,
            registered(None),
            "documents={documents} issuer={issuer}"
        );
    }
}

#[tokio::test]
async fn only_a_checked_service_may_go_without_the_issuer_and_only_where_nothing_registers() {
    use connector_catalog::SHIPPED_FIXTURE;
    use connector_catalog::tests::{connection, hold_served_copy, shipped_with};
    use serde_json::json;
    let _env = crate::test_support::lock_test_env();
    let home = tempfile::tempdir().unwrap();
    let _home = crate::test_support::EnvVarGuard::set("CODEWHALE_HOME", home.path());
    let checked = "https://mcp.tracker.example/mcp";
    let listed = "https://mcp.ledger.example/mcp";
    let moved = "https://mcp.atlas.example/mcp";
    let shipped = shipped_with(
        json!([
            connection("atlas", moved),
            connection("ledger", listed),
            connection("tracker", checked)
        ]),
        json!([
            {"id": "atlas", "url": moved, "issuer": "https://auth.atlas.example"},
            {"id": "tracker", "url": checked, "issuer": ISSUER}
        ]),
    );
    let document_only = |dynamic_registration| McpOAuthDiscovery {
        client_id_metadata_documents: true,
        dynamic_registration,
        ..Default::default()
    };
    let with = |url: &'static str, oauth: Option<serde_json::Value>, registers| async move {
        let oauth = oauth.map(configured);
        SHIPPED_FIXTURE
            .scope(
                shipped,
                choose_at(
                    url,
                    oauth.as_ref(),
                    document_only(registers),
                    Some(published()),
                ),
            )
            .await
    };
    assert_eq!(with(checked, None, false).await.unwrap(), hosted());
    for (url, case) in [
        (listed, "being listed is not enough"),
        (moved, "it now names another sign-in service"),
        ("https://mcp.example.com/mcp", "typed"),
        ("https://mcp.tracker.example/mcp/other", "another path"),
        ("https://mcp.tracker.example:8443/mcp", "another port"),
        ("https://mcp.tracker.example:443/mcp", "another spelling"),
        (
            "https://mcp.tracker.example.evil.example/mcp",
            "another host",
        ),
    ] {
        assert!(with(url, None, false).await.is_err(), "{case}: {url}");
        assert_eq!(
            with(url, None, true).await.unwrap(),
            registered(None),
            "registration still comes first: {url}"
        );
    }
    assert_eq!(with(checked, None, true).await.unwrap(), registered(None));
    for other in [
        "https://auth.tracker.example/",
        "https://auth.tracker.example:443",
        "https://auth.tracker.example/tenant",
    ] {
        assert!(
            !SHIPPED_FIXTURE
                .scope(
                    shipped,
                    connector_catalog::allows_shared_client(checked, other)
                )
                .await,
            "{other}"
        );
    }
    assert!(
        with(
            listed,
            Some(json!({"client_metadata_url": HOSTED_CLIENT_METADATA_URL})),
            false
        )
        .await
        .is_err(),
        "naming the shared document explicitly does not authorize it"
    );
    let opted_out = json!({"client_metadata_url": ""});
    assert_eq!(
        with(listed, Some(opted_out), false).await.unwrap(),
        registered(None)
    );
    let own = "https://example.com/client.json";
    assert_eq!(
        with(listed, Some(json!({"client_metadata_url": own})), false)
            .await
            .unwrap(),
        registered(Some(own)),
        "a document of one's own keeps a callback of its own"
    );

    let claims = json!([
        {"id": "ledger", "url": listed, "issuer": ISSUER},
        {"id": "tracker", "url": checked, "issuer": ISSUER}
    ]);
    hold_served_copy(
        json!([connection("ledger", listed), connection("tracker", checked)]),
        claims.clone(),
    );
    assert_eq!(with(checked, None, false).await.unwrap(), hosted());
    assert!(
        with(listed, None, false).await.is_err(),
        "a downloaded copy may not grant the exception"
    );
    let mut changed = connection("tracker", checked);
    changed["auth"] = json!("bearer");
    for other in [
        changed,
        connection("tracker", listed),
        connection("ledger", checked),
    ] {
        hold_served_copy(json!([other]), claims.clone());
        assert!(
            with(checked, None, false).await.is_err(),
            "the same reviewed service must still be listed"
        );
    }
    hold_served_copy(json!([connection("ledger", listed)]), claims);
    assert!(
        with(checked, None, false).await.is_err(),
        "a downloaded copy may take it away"
    );
}

#[tokio::test]
async fn an_unusable_document_falls_back_to_registration() {
    for served in [
        None,
        Some("<!doctype html>".to_owned()),
        Some(document(
            "https://elsewhere.example/client.json",
            &["http://127.0.0.1/callback"],
        )),
        Some(document(HOSTED_CLIENT_METADATA_URL, &[])),
        Some(document(
            HOSTED_CLIENT_METADATA_URL,
            &["http://127.0.0.1/other"],
        )),
    ] {
        assert_eq!(
            choose(None, discovery(true, true), served.clone()).await,
            registered(None),
            "{served:?}"
        );
    }
}

#[tokio::test]
async fn configured_clients_keep_priority_and_their_own_callback() {
    let own = "https://client.example/oauth.json";
    let preregistered = configured(serde_json::json!({
        "client_id": "mine", "issuer": "https://auth.example"
    }));
    assert_eq!(
        choose(
            Some(&preregistered),
            discovery(true, true),
            Some(published())
        )
        .await,
        registered(None)
    );
    let operator = configured(serde_json::json!({"client_metadata_url": own}));
    assert_eq!(
        choose(
            Some(&operator),
            discovery(true, true),
            Some(document(own, &["http://127.0.0.1/callback/abc"])),
        )
        .await,
        registered(Some(own))
    );
    assert_eq!(
        choose(
            Some(&operator),
            discovery(true, true),
            Some(document(own, &["http://127.0.0.1/callback"])),
        )
        .await,
        ClientChoice {
            metadata_url: Some(own.to_owned()),
            redirect_uri: callbacks().shared,
        }
    );
}

#[tokio::test]
async fn an_empty_document_setting_registers_a_client_instead() {
    let opted_out = configured(serde_json::json!({"client_metadata_url": ""}));
    assert_eq!(
        choose(Some(&opted_out), discovery(true, true), Some(published())).await,
        registered(None)
    );
    let registers = McpOAuthDiscovery {
        dynamic_registration: true,
        ..discovery(true, true)
    };
    let mut url = Url::parse("https://auth.example/authorize").unwrap();
    assert_eq!(refused_client_hint(url.as_str(), &registers), "");
    url.query_pairs_mut()
        .append_pair("client_id", HOSTED_CLIENT_METADATA_URL);
    assert!(refused_client_hint(url.as_str(), &registers).contains("oauth.client_metadata_url"));
    assert_eq!(
        refused_client_hint(url.as_str(), &discovery(true, false)),
        "",
        "registering is no way out where the service registers nobody"
    );
}

#[test]
fn only_a_loopback_callback_may_differ_by_port() {
    let listed = |entry: &str, callback: &str| lists_callback(&[entry.to_owned()], callback);
    assert!(listed(
        "http://127.0.0.1/callback",
        "http://127.0.0.1:1/callback"
    ));
    assert!(listed(
        "http://127.0.0.1:1/callback",
        "http://127.0.0.1:1/callback"
    ));
    assert!(!listed(
        "http://127.0.0.1:2/callback",
        "http://127.0.0.1:1/callback"
    ));
    assert!(!listed(
        "http://localhost/callback",
        "http://127.0.0.1:1/callback"
    ));
    assert!(!listed(
        "http://127.0.0.1/callback",
        "http://127.0.0.1:1/callback/abc"
    ));
    assert!(!listed(
        "https://127.0.0.1/callback",
        "http://127.0.0.1:1/callback"
    ));
    assert!(!listed(
        "https://app.example/callback",
        "https://app.example:8443/callback"
    ));
    assert!(listed(
        "https://app.example/callback",
        "https://app.example/callback"
    ));
}

#[tokio::test]
async fn the_document_request_is_bounded_and_carries_no_server_headers() {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let origin = format!("http://{}", listener.local_addr().unwrap());
    let seen = Arc::new(Mutex::new(Vec::<String>::new()));
    let requests = Arc::clone(&seen);
    let served = origin.clone();
    let task = tokio::spawn(async move {
        while let Ok((mut socket, _)) = listener.accept().await {
            let mut buffer = vec![0u8; 8192];
            let read = socket.read(&mut buffer).await.unwrap_or(0);
            let request = String::from_utf8_lossy(&buffer[..read]).into_owned();
            let path = request.split_whitespace().nth(1).unwrap_or("").to_owned();
            requests.lock().unwrap().push(request);
            let good = document(&format!("{served}{path}"), &["http://127.0.0.1/callback"]);
            let (status, extra, body) = match path.as_str() {
                "/good.json" => ("200 OK", String::new(), good),
                "/moved.json" => (
                    "302 Found",
                    format!("Location: {served}/good.json\r\n"),
                    String::new(),
                ),
                "/large.json" => ("200 OK", String::new(), " ".repeat(MAX_DOCUMENT_BYTES + 1)),
                _ => ("404 Not Found", String::new(), String::new()),
            };
            let _ = socket
                .write_all(
                    format!(
                        "HTTP/1.1 {status}\r\n{extra}Connection: close\r\nContent-Length: {}\r\n\r\n{body}",
                        body.len()
                    )
                    .as_bytes(),
                )
                .await;
        }
    });
    let mut headers = reqwest::header::HeaderMap::new();
    headers.insert("x-workspace-key", "private".parse().unwrap());
    let client = client(&format!("{origin}/mcp")).with_default_headers(headers);
    let read = |path: &str| {
        let client = client.clone();
        let url = format!("{origin}{path}");
        async move { read_document(&client, &url).await }
    };
    assert_eq!(
        read("/good.json").await.unwrap().redirect_uris,
        ["http://127.0.0.1/callback"]
    );
    assert!(read("/moved.json").await.is_err());
    assert!(read("/large.json").await.is_err());
    assert!(read("/absent.json").await.is_err());
    task.abort();
    let seen = seen.lock().unwrap();
    assert_eq!(seen.len(), 4, "a redirect must not be followed");
    assert!(
        seen.iter()
            .all(|request| !request.to_ascii_lowercase().contains("x-workspace-key"))
    );
}
