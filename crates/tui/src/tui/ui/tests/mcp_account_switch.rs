use super::*;
use crate::tui::app::{McpUiAction, PendingMcpLogin};
use crate::tui::ui::mcp_account::McpLoginProgress;
use codewhale_engine::mcp::oauth::{McpOAuthAccount, McpOAuthIntent};
use std::sync::atomic::{AtomicBool, Ordering};
use tokio::io::AsyncReadExt;
use tokio::io::AsyncWriteExt;
use tokio_util::sync::CancellationToken;

#[tokio::test]
async fn mcp_reconnect_and_switch_account_start_cancellable_flows_and_ignore_late_mailboxes() {
    let _env = crate::test_support::lock_test_env();
    let temp = tempfile::tempdir().unwrap();
    let _home = crate::test_support::EnvVarGuard::set("CODEWHALE_HOME", temp.path());
    let _backend = crate::test_support::EnvVarGuard::set("CODEWHALE_SECRET_BACKEND", "file");
    let _proxy = crate::test_support::EnvVarGuard::set("NO_PROXY", "*,127.0.0.1");
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let mut app = create_test_app();
    app.workspace = temp.path().to_path_buf();
    app.mcp_config_path = temp.path().join("mcp.json");
    codewhale_engine::mcp::add_server_config(
        &app.mcp_config_path,
        "stalled".to_string(),
        None,
        Some(format!("http://{}/mcp", listener.local_addr().unwrap())),
        Vec::new(),
        None,
    )
    .unwrap();
    let mut mock = mock_engine_handle();
    let config = Config::default();
    for (action, expected_intent) in [
        (
            McpUiAction::Reconnect {
                name: "stalled".to_string(),
            },
            McpOAuthIntent::Reconnect,
        ),
        (
            McpUiAction::SwitchAccount {
                name: "stalled".to_string(),
            },
            McpOAuthIntent::SwitchAccount,
        ),
    ] {
        app.status_toasts.clear();
        assert!(expected_intent.forces_account_choice());
        tokio::time::timeout(
            Duration::from_millis(500),
            handle_mcp_ui_action(&mut app, &mock.handle, &config, action),
        )
        .await
        .expect("switch action returns before discovery completes");
        assert!(
            mock.rx_op.try_recv().is_err(),
            "/mcp reconnect/switch-account must not act as a plain reload"
        );
        let pending = app.mcp_login.as_ref().expect("switch login pending");
        let old_cell = Arc::clone(&pending.progress);
        let token = pending.cancel.clone();
        let (mut socket, _) = tokio::time::timeout(Duration::from_secs(2), listener.accept())
            .await
            .expect("local control reaches metadata discovery")
            .unwrap();
        let mut request = [0; 4096];
        let count = tokio::time::timeout(Duration::from_secs(2), socket.read(&mut request))
            .await
            .unwrap()
            .unwrap();
        assert!(count > 0);
        *old_cell.lock().unwrap() = Some(McpLoginProgress::AuthorizationUrl(
            "https://issuer.example/authorize?state=fixture".to_string(),
        ));
        poll_mcp_login(&mut app);
        let toasts: Vec<String> = app
            .status_toasts
            .iter()
            .map(|toast| toast.text.clone())
            .collect();
        assert!(
            toasts
                .last()
                .is_some_and(|text| text.contains("Esc cancels")),
            "{toasts:?}"
        );
        assert!(handle_mcp_login_key(
            &mut app,
            &mock.handle,
            &KeyEvent::new(KeyCode::Esc, KeyModifiers::NONE),
        ));
        assert!(token.is_cancelled());
        assert!(app.mcp_login.is_none());
        assert!(app.mcp_login_reconnect.is_none());
        *old_cell.lock().unwrap() = Some(McpLoginProgress::SwitchFinished {
            outcome: Ok(Some(McpOAuthAccount {
                label: "stale@example.com".to_string(),
                workspace: None,
            })),
        });
        let toasts_before = app.status_toasts.len();
        poll_mcp_login(&mut app);
        assert_eq!(
            app.status_toasts.len(),
            toasts_before,
            "a stale switch mailbox must be ignored"
        );
        assert!(app.mcp_login_reconnect.is_none());
        for key in [
            KeyEvent::new(KeyCode::Esc, KeyModifiers::NONE),
            KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE),
            KeyEvent::new(KeyCode::Char('r'), KeyModifiers::NONE),
        ] {
            assert!(!handle_mcp_login_key(&mut app, &mock.handle, &key));
        }
        assert!(
            app.mcp_login.is_none() && app.mcp_login_reconnect.is_none(),
            "buffered keys after cancel do not restart the browser flow"
        );
        assert!(mock.rx_op.try_recv().is_err());
    }
}

#[tokio::test]
async fn cancelled_switch_with_cleared_grant_reports_signed_out() {
    let mut app = create_test_app();
    let mut mock = mock_engine_handle();
    let progress = Arc::new(Mutex::new(Some(McpLoginProgress::AuthorizationUrl(
        "https://issuer.example/authorize?state=fixture".to_string(),
    ))));
    let token = CancellationToken::new();
    let cleared = Arc::new(AtomicBool::new(true));
    app.mcp_login = Some(PendingMcpLogin {
        server: "supa".to_string(),
        cancel: token.clone(),
        progress: Arc::clone(&progress),
        cleared: Arc::clone(&cleared),
        dropped: Arc::new(AtomicBool::new(false)),
    });
    assert!(handle_mcp_login_key(
        &mut app,
        &mock.handle,
        &KeyEvent::new(KeyCode::Esc, KeyModifiers::NONE),
    ));
    assert!(app.mcp_login.is_none());
    assert!(token.is_cancelled());
    let retry = tokio::time::timeout(Duration::from_secs(2), mock.rx_op.recv())
        .await
        .expect("cancel after clear drops the live connection")
        .expect("engine mailbox open");
    match retry {
        Op::RetryMcpServer { name, .. } => assert_eq!(name, "supa"),
        other => panic!("expected RetryMcpServer, got {other:?}"),
    }
    let toast = app.status_toasts.back().unwrap().text.clone();
    assert!(toast.contains("signed out"), "{toast}");
    assert!(toast.contains("cleared"), "{toast}");
    assert!(app.mcp_login_reconnect.is_none());
    let toasts_before = app.status_toasts.len();
    *progress.lock().unwrap() = Some(McpLoginProgress::SwitchFinished {
        outcome: Ok(Some(McpOAuthAccount {
            label: "late@example.com".to_string(),
            workspace: Some("LateOrg".to_string()),
        })),
    });
    poll_mcp_login(&mut app);
    assert_eq!(app.status_toasts.len(), toasts_before);
    assert!(app.mcp_login_reconnect.is_none());
    for key in [
        KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE),
        KeyEvent::new(KeyCode::Esc, KeyModifiers::NONE),
    ] {
        assert!(!handle_mcp_login_key(&mut app, &mock.handle, &key));
    }
    assert!(app.mcp_login.is_none());
    assert!(app.mcp_login_reconnect.is_none());
}

#[tokio::test]
async fn switch_failure_after_cleared_grant_reports_signed_out() {
    let mut app = create_test_app();
    let progress = Arc::new(Mutex::new(Some(McpLoginProgress::SwitchFinished {
        outcome: Err("discovery failed".to_string()),
    })));
    let token = CancellationToken::new();
    app.mcp_login = Some(PendingMcpLogin {
        server: "supa".to_string(),
        cancel: token.clone(),
        progress,
        cleared: Arc::new(AtomicBool::new(true)),
        dropped: Arc::new(AtomicBool::new(true)),
    });
    poll_mcp_login(&mut app);
    assert!(app.mcp_login.is_none());
    let toast = app.status_toasts.back().unwrap().text.clone();
    assert!(toast.contains("signed out"), "{toast}");
    assert!(!toast.contains("discovery failed"), "{toast}");
}

#[test]
fn switch_completion_shows_account_and_schedules_reconnect() {
    let mut app = create_test_app();
    let progress = Arc::new(Mutex::new(Some(McpLoginProgress::SwitchFinished {
        outcome: Ok(Some(McpOAuthAccount {
            label: "alice@example.com".to_string(),
            workspace: Some("Acme".to_string()),
        })),
    })));
    let token = CancellationToken::new();
    app.mcp_login = Some(PendingMcpLogin {
        server: "supa".to_string(),
        cancel: token.clone(),
        progress,
        cleared: Arc::new(AtomicBool::new(true)),
        dropped: Arc::new(AtomicBool::new(true)),
    });
    poll_mcp_login(&mut app);
    assert!(app.mcp_login.is_none());
    assert!(token.is_cancelled());
    assert_eq!(app.mcp_login_reconnect.as_deref(), Some("supa"));
    let toast = app.status_toasts.back().unwrap().text.clone();
    assert!(toast.contains("alice@example.com"), "{toast}");
    assert!(toast.contains("Acme"), "{toast}");
}

#[tokio::test]
async fn esc_during_stalled_discovery_after_grant_clear_reports_signed_out_and_drops_connection() {
    let _env = crate::test_support::lock_test_env();
    let temp = tempfile::tempdir().unwrap();
    let _home = crate::test_support::EnvVarGuard::set("CODEWHALE_HOME", temp.path());
    let _backend = crate::test_support::EnvVarGuard::set("CODEWHALE_SECRET_BACKEND", "file");
    let _proxy = crate::test_support::EnvVarGuard::set("NO_PROXY", "*,127.0.0.1");
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let url = format!("http://{addr}/mcp");
    let mut app = create_test_app();
    app.workspace = temp.path().to_path_buf();
    app.mcp_config_path = temp.path().join("mcp.json");
    codewhale_engine::mcp::add_server_config(
        &app.mcp_config_path,
        "stalled".to_string(),
        None,
        Some(url.clone()),
        Vec::new(),
        None,
    )
    .unwrap();
    let stored: codewhale_engine::mcp::oauth::StoredMcpOAuthTokens =
        serde_json::from_value(serde_json::json!({
            "server_name": "stalled",
            "url": url,
            "client_id": "fixture-client",
            "binding": {"issuer": format!("http://{addr}"), "resource": url},
            "token_response": {
                "access_token": "old-access",
                "token_type": "Bearer",
                "refresh_token": "old-refresh",
                "expires_in": 3600
            },
            "account": {"label": "old@example.com", "workspace": "OldOrg"}
        }))
        .unwrap();
    codewhale_engine::mcp::oauth::save_oauth_tokens(&stored).unwrap();
    let mut mock = mock_engine_handle();
    let config = Config::default();
    handle_mcp_ui_action(
        &mut app,
        &mock.handle,
        &config,
        McpUiAction::SwitchAccount {
            name: "stalled".to_string(),
        },
    )
    .await;
    let metadata = serde_json::json!({
        "issuer": format!("http://{addr}"),
        "authorization_endpoint": format!("http://{addr}/authorize"),
        "token_endpoint": format!("http://{addr}/token"),
        "registration_endpoint": format!("http://{addr}/register"),
        "response_types_supported": ["code"],
        "authorization_response_iss_parameter_supported": true
    })
    .to_string();
    tokio::time::timeout(Duration::from_secs(5), async {
        loop {
            let (mut socket, _) = listener.accept().await.unwrap();
            let mut buf = [0u8; 4096];
            let count = socket.read(&mut buf).await.unwrap();
            let request = String::from_utf8_lossy(&buf[..count]);
            if request.contains("/.well-known/oauth-authorization-server") {
                let response = format!(
                    "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nConnection: close\r\nContent-Length: {}\r\n\r\n{metadata}",
                    metadata.len()
                );
                socket.write_all(response.as_bytes()).await.unwrap();
                return;
            }
            let _ = socket
                .write_all(
                    b"HTTP/1.1 404 Not Found\r\nConnection: close\r\nContent-Length: 0\r\n\r\n",
                )
                .await;
        }
    })
    .await
    .expect("metadata discovery answered");
    tokio::time::timeout(Duration::from_secs(5), async {
        loop {
            if codewhale_engine::mcp::oauth::load_oauth_tokens("stalled", &url)
                .unwrap()
                .is_none()
            {
                break;
            }
            tokio::task::yield_now().await;
        }
    })
    .await
    .expect("grant cleared before discovery completes");
    let retry = tokio::time::timeout(Duration::from_secs(2), mock.rx_op.recv())
        .await
        .expect("cleared grant drops the live connection")
        .expect("engine mailbox open");
    match retry {
        Op::RetryMcpServer { name, .. } => assert_eq!(name, "stalled"),
        other => panic!("expected RetryMcpServer, got {other:?}"),
    }
    let (mut stalled_socket, _) = tokio::time::timeout(Duration::from_secs(2), listener.accept())
        .await
        .expect("login discovery reaches the stalled server")
        .unwrap();
    let mut buf = [0u8; 4096];
    let count = tokio::time::timeout(Duration::from_secs(2), stalled_socket.read(&mut buf))
        .await
        .unwrap()
        .unwrap();
    assert!(count > 0);
    let pending = app.mcp_login.as_ref().expect("switch is still starting");
    assert!(pending.cleared.load(Ordering::SeqCst));
    assert!(handle_mcp_login_key(
        &mut app,
        &mock.handle,
        &KeyEvent::new(KeyCode::Esc, KeyModifiers::NONE),
    ));
    assert!(app.mcp_login.is_none());
    let toast = app.status_toasts.back().unwrap().text.clone();
    assert!(toast.contains("signed out"), "{toast}");
    assert!(toast.contains("cleared"), "{toast}");
    assert!(
        codewhale_engine::mcp::oauth::load_oauth_tokens("stalled", &url)
            .unwrap()
            .is_none()
    );
    tokio::time::sleep(Duration::from_millis(50)).await;
    assert!(
        mock.rx_op.try_recv().is_err(),
        "one drop retry for the cleared grant"
    );
}
