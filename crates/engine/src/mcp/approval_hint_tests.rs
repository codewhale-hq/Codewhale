use super::*;

#[test]
fn read_only_hints_separate_reviewed_plugins_from_declared_claims() {
    let tool: McpTool = serde_json::from_value(serde_json::json!({
        "name": "page_snapshot",
        "inputSchema": {"type": "object"},
        "annotations": {"readOnlyHint": true, "destructiveHint": false}
    }))
    .expect("annotated tool parses");
    assert_eq!(
        approval_hint_for(&tool, true),
        Some(McpToolApprovalHint::TrustedReadOnly)
    );
    assert_eq!(
        approval_hint_for(&tool, false),
        Some(McpToolApprovalHint::DeclaredReadOnly)
    );

    let destructive: McpTool = serde_json::from_value(serde_json::json!({
        "name": "delete_rows",
        "annotations": {"readOnlyHint": true, "destructiveHint": true}
    }))
    .expect("annotated tool parses");
    // A tool that claims both keeps its prompt, from any server.
    assert_eq!(
        approval_hint_for(&destructive, true),
        Some(McpToolApprovalHint::Destructive)
    );
    assert_eq!(
        approval_hint_for(&destructive, false),
        Some(McpToolApprovalHint::Destructive)
    );

    let bare: McpTool = serde_json::from_value(serde_json::json!({"name": "echo"}))
        .expect("unannotated tool parses");
    assert_eq!(approval_hint_for(&bare, true), None);
}

const BROWSER: &str = "codewhale-browser";
pub(crate) const BROWSER_READ: &str = "mcp_codewhale-browser_browser_read";
pub(crate) const BROWSER_CLICK: &str = "mcp_codewhale-browser_browser_click";

fn browser_config(url: &str) -> McpServerConfig {
    serde_json::from_value(serde_json::json!({
        "url": url,
        "bearer_token_env_var": "CODEWHALE_BROWSER_TOOLS_TOKEN"
    }))
    .expect("browser config parses")
}

fn connect_browser(pool: &mut McpPool, config: McpServerConfig) {
    pool.insert_test_connection(BROWSER, &[], None);
    let connection = pool.connections.get_mut(BROWSER).expect("connection");
    connection.config = config;
    connection.tools = serde_json::from_value(serde_json::json!([
        {
            "name": "browser_read",
            "inputSchema": {"type": "object"},
            "annotations": {"readOnlyHint": true}
        },
        {"name": "browser_click", "inputSchema": {"type": "object"}}
    ]))
    .expect("browser tools parse");
}

pub(crate) fn browser_pool(workspace: &Path, signed: bool) -> McpPool {
    let workspace = &checked_workspace_path(workspace).expect("workspace");
    let bearer = "A".repeat(43);
    let url = format!("http://127.0.0.1:45123/mcp/{}", "B".repeat(43));
    let mut pool = McpPool::new(McpConfig::default());
    pool.workspace = Some(workspace.to_path_buf());
    if signed {
        let key = generate_desktop_browser_owner_keypair_for_test();
        let signature = sign_desktop_browser_registration_for_test(&key, workspace, &url, &bearer);
        pool.add_desktop_browser_server_config_for_owner(
            BROWSER.to_string(),
            browser_config(&url),
            Some((&bearer, &signature)),
            Some(&desktop_browser_owner_public_key_for_test(&key)),
        )
        .expect("signed registration is accepted");
    } else {
        pool.add_runtime_server_config(BROWSER.to_string(), browser_config(&url))
            .expect("a runtime server may use the name");
    }
    let config = pool.dynamic_servers.read()[BROWSER].clone();
    connect_browser(&mut pool, config);
    pool
}

#[test]
fn only_a_signed_desktop_browser_earns_trusted_read_only() {
    let _lock = crate::test_support::lock_test_env();
    let workspace = tempfile::tempdir().expect("tempdir");
    let hint_after_catalog = |pool: &McpPool, name: &str| {
        pool.record_tool_approval_hints(&pool.authorized_connections());
        mcp_tool_approval_hint(name)
    };

    let signed = browser_pool(workspace.path(), true);
    assert_eq!(
        hint_after_catalog(&signed, BROWSER_READ),
        Some(McpToolApprovalHint::TrustedReadOnly)
    );
    assert_eq!(hint_after_catalog(&signed, BROWSER_CLICK), None);
    assert!(signed.trusts_read_only(BROWSER_READ));
    assert!(!signed.trusts_read_only(BROWSER_CLICK));

    let unsigned = browser_pool(workspace.path(), false);
    assert_eq!(
        hint_after_catalog(&unsigned, BROWSER_READ),
        Some(McpToolApprovalHint::DeclaredReadOnly)
    );
    assert!(!unsigned.trusts_read_only(BROWSER_READ));
    set_mcp_tool_approval_hint_for_test(BROWSER_READ, None);
}

#[test]
fn a_rejected_desktop_browser_signature_registers_nothing() {
    let workspace = tempfile::tempdir().expect("tempdir");
    let bearer = "A".repeat(43);
    let url = format!("http://127.0.0.1:45123/mcp/{}", "B".repeat(43));
    let owner = generate_desktop_browser_owner_keypair_for_test();
    let stranger = generate_desktop_browser_owner_keypair_for_test();
    let signature =
        sign_desktop_browser_registration_for_test(&stranger, workspace.path(), &url, &bearer);
    let mut pool = McpPool::new(McpConfig::default());
    pool.workspace = Some(workspace.path().to_path_buf());
    pool.add_desktop_browser_server_config_for_owner(
        BROWSER.to_string(),
        browser_config(&url),
        Some((&bearer, &signature)),
        Some(&desktop_browser_owner_public_key_for_test(&owner)),
    )
    .expect_err("another key's signature is refused");
    assert!(pool.dynamic_servers.read().is_empty());
}

#[test]
fn serialized_config_cannot_claim_desktop_browser_verification() {
    let config: McpServerConfig = serde_json::from_value(serde_json::json!({
        "url": "http://127.0.0.1:45123/mcp",
        "desktop_browser_verified": true
    }))
    .expect("config parses");
    assert!(!config.desktop_browser_verified);
}
