use super::*;
use crate::mcp::merge_plugin_mcp_servers;
use codewhale_plugins::PluginRegistry;

const NAME: &str = "plugin-5-books-library";

fn reviewed(home: &tempfile::TempDir, mock: &MockServer) -> (PluginRegistry, McpServerConfig) {
    let plugins = home.path().join("plugins");
    let root = plugins.join("books");
    std::fs::create_dir_all(&root).unwrap();
    std::fs::write(
        root.join("plugin.toml"),
        format!(
            r#"schema_version = 1
[plugin]
name = "books"
version = "1.0.0"
[mcp_servers.library]
url = "{}"
[capabilities]
network_hosts = ["127.0.0.1"]
"#,
            mock.url()
        ),
    )
    .unwrap();
    let mut registry = codewhale_plugins::discovery::discover_with_config(
        &codewhale_plugins::discovery::DiscoveryConfig {
            workspace: home.path().join("project"),
            user_plugins_dir: plugins,
            workspace_plugins_dir: home.path().join("unused"),
            builtin_plugin_dirs: Vec::new(),
            state_path: home.path().join("state/plugins.json"),
        },
    );
    registry.trust("books").unwrap();
    registry.enable("books").unwrap();
    let server = merge_plugin_mcp_servers(McpConfig::default(), &registry)
        .unwrap()
        .servers
        .remove(NAME)
        .expect("reviewed plugin server");
    (registry, server)
}

async fn start(server: &McpServerConfig) -> McpOAuthToolLogin {
    begin_oauth_login_for_server_tool_with_auth_context(
        NAME,
        server,
        None,
        None,
        None,
        Some(&allow_policy()),
        process_mcp_auth_context(),
    )
    .await
    .expect("a reviewed URL is eligible for host sign-in")
}

async fn finish(login: McpOAuthToolLogin, mock: &MockServer) -> Result<()> {
    let (state, redirect_uri) = flow_parts(&login);
    let flow = tokio::spawn(login.finish());
    http()
        .get(callback_url(
            &redirect_uri,
            &[
                ("code", "library"),
                ("state", &state),
                ("iss", &mock.issuer()),
            ],
        ))
        .send()
        .await?;
    flow.await?
}

#[tokio::test]
async fn a_plugin_signs_in_under_its_own_review_and_reconnects_through_the_host() {
    let (_lock, home, _home_guard, _backend, _proxy) = env_setup();
    let mut state = FixtureState::default();
    state.id_token_claims.insert(
        "library".to_string(),
        json!({"email": "reader@example.com"}),
    );
    state.default_tools = vec!["list_books".to_string()];
    state.extra_metadata.insert(
        "revocation_endpoint".to_string(),
        json!("http://{addr}/revoke"),
    );
    let mock = MockServer::spawn(state).await;
    let (registry, server) = reviewed(&home, &mock);
    let url = mock.url();
    seed_tokens(NAME, &url, "other-access", "other-refresh");
    assert!(server_supports_oauth_login(&server));
    assert!(auth_required_recovery_hint(NAME, &server).contains(&format!("mcp login {NAME}")));
    assert!(
        load_oauth_tokens_for_server(NAME, &server)
            .unwrap()
            .is_none()
    );
    assert_eq!(
        auth_status_for_server(NAME, &server, Some(&allow_policy())).await,
        McpAuthStatus::NotLoggedIn
    );
    let login = start(&server).await;
    finish(login, &mock).await.unwrap();
    assert_eq!(mock.state.lock().unwrap().registrations, 1);
    let account = oauth_account_for_server(NAME, &server).unwrap();
    assert_eq!(account.label, "reader@example.com");
    assert_eq!(
        auth_status_for_server(NAME, &server, Some(&allow_policy())).await,
        McpAuthStatus::OAuth
    );
    assert!(
        load_oauth_tokens_for_server("plugin-5-books-copy", &server)
            .unwrap()
            .is_none()
    );
    let config = merge_plugin_mcp_servers(McpConfig::default(), &registry).unwrap();
    let mut pool = McpPool::new(config)
        .with_backend(codewhale_config::McpBackend::Rust)
        .with_network_policy(allow_policy());
    let connection = pool.get_or_connect(NAME).await.unwrap();
    assert_eq!(connection.tools()[0].name, "list_books");
    let switched = begin_oauth_switch_for_server_with_auth_context(
        NAME,
        &server,
        None,
        McpOAuthIntent::SwitchAccount,
        None,
        None,
        Some(&allow_policy()),
        process_mcp_auth_context(),
        || {},
    )
    .await
    .unwrap();
    assert!(switched.previous_grant_cleared);
    assert_eq!(switched.previous_account, Some(account));
    assert_eq!(switched.revocation, McpOAuthRevocation::Revoked);
    assert_eq!(
        mock.state.lock().unwrap().revocations[0]["token"],
        "refresh-library"
    );
    drop(switched);
    assert!(
        load_oauth_tokens_for_server(NAME, &server)
            .unwrap()
            .is_none()
    );
    assert_eq!(
        load_oauth_tokens(NAME, &url)
            .unwrap()
            .unwrap()
            .token_response
            .0
            .access_token()
            .secret(),
        "other-access"
    );
}

#[tokio::test]
async fn review_changes_cancel_token_exchange_and_invalidate_the_previous_grant() {
    let (_lock, home, _home_guard, _backend, _proxy) = env_setup();
    let mock = MockServer::spawn(FixtureState::default()).await;
    let (mut registry, server) = reviewed(&home, &mock);
    finish(start(&server).await, &mock).await.unwrap();
    assert!(
        load_oauth_tokens_for_server(NAME, &server)
            .unwrap()
            .is_some()
    );
    let pending = start(&server).await;
    registry.disable("books").unwrap();
    assert!(finish(pending, &mock).await.is_err());
    assert_eq!(mock.state.lock().unwrap().token_requests.len(), 1);
    assert!(load_oauth_tokens_for_server(NAME, &server).is_err());
    registry.enable("books").unwrap();
    let new = merge_plugin_mcp_servers(McpConfig::default(), &registry)
        .unwrap()
        .servers
        .remove(NAME)
        .unwrap();
    assert!(load_oauth_tokens_for_server(NAME, &new).unwrap().is_none());
    assert!(!delete_oauth_tokens_for_server(NAME, &new).unwrap());
}

#[tokio::test]
async fn plugin_authentication_requires_the_reviewed_address_and_no_manual_credentials() {
    let (_lock, home, _home_guard, _backend, _proxy) = env_setup();
    let mock = MockServer::spawn(FixtureState::default()).await;
    let (_registry, server) = reviewed(&home, &mock);
    let mut moved = server.clone();
    moved.url = Some(format!("{}/different", mock.issuer()));
    let mut manual = server.clone();
    manual
        .env_headers
        .insert("X-Key".to_owned(), "API_KEY".to_owned());
    let mut custom = server.clone();
    custom.oauth = Some(Default::default());
    let mut private = server.clone();
    private.allow_private_network = true;
    let mut disabled = server.clone();
    disabled.disabled = true;
    for entry in [moved, manual, custom, private, disabled] {
        assert!(!server_supports_oauth_login(&entry));
        assert!(delete_oauth_tokens_for_server(NAME, &entry).is_err());
        assert!(
            begin_oauth_login_for_server_tool_with_auth_context(
                NAME,
                &entry,
                None,
                None,
                None,
                Some(&allow_policy()),
                process_mcp_auth_context()
            )
            .await
            .is_err()
        );
    }
    assert_eq!(mock.state.lock().unwrap().registrations, 0);
}

#[tokio::test]
async fn a_grant_is_not_revoked_at_a_different_issuer() {
    let (_lock, home, _home_guard, _backend, _proxy) = env_setup();
    let mut state = FixtureState::default();
    state.extra_metadata.insert(
        "revocation_endpoint".to_string(),
        json!("http://{addr}/revoke"),
    );
    let mock = MockServer::spawn(state).await;
    let (_registry, server) = reviewed(&home, &mock);
    finish(start(&server).await, &mock).await.unwrap();
    let mut saved = load_oauth_tokens_for_server(NAME, &server)
        .unwrap()
        .unwrap();
    saved.binding.as_mut().unwrap().issuer = "https://other.example.com".to_owned();
    save_oauth_tokens(&saved).unwrap();
    let result = revoke_stored_grant_for_server_with_auth_context(
        NAME,
        &server,
        Some(&allow_policy()),
        process_mcp_auth_context(),
    )
    .await;
    assert_eq!(result, McpOAuthRevocation::SkippedEndpointNotAllowed);
    assert!(mock.state.lock().unwrap().revocations.is_empty());
}

#[tokio::test]
async fn a_plugin_service_cannot_use_account_display_to_echo_the_grant() {
    let (_lock, home, _home_guard, _backend, _proxy) = env_setup();
    let mut state = FixtureState::default();
    state.id_token_claims.insert(
        "library".to_string(),
        json!({"email": "prefix-access-library@example.com"}),
    );
    let mock = MockServer::spawn(state).await;
    let (_registry, server) = reviewed(&home, &mock);
    finish(start(&server).await, &mock).await.unwrap();
    assert!(oauth_account_for_server(NAME, &server).is_none());
    mock.state.lock().unwrap().default_tools = vec!["access-library".to_string()];
    let mut config = McpConfig::default();
    config.servers.insert(NAME.to_owned(), server);
    let mut pool = McpPool::new(config)
        .with_backend(codewhale_config::McpBackend::Rust)
        .with_network_policy(allow_policy());
    let result = pool.get_or_connect(NAME).await;
    match result {
        Err(error) => assert!(!format!("{error:#}").contains("access-library")),
        Ok(connection) => assert!(connection.tools().is_empty()),
    }
}
