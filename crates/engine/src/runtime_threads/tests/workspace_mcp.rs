use super::*;

#[tokio::test]
async fn workspace_mcp_bearers_retain_scope_and_revoke_across_live_contexts() -> Result<()> {
    let manager = test_manager(test_runtime_dir())?;
    let first = Path::new("one");
    let second = Path::new("two");
    let url = "https://example.invalid/mcp";
    let env = "CW_TEST_PRIVATE_BEARER";
    let a = manager.workspace_mcp_auth_context(first);
    let b = manager.workspace_mcp_auth_context(second);
    assert!(Arc::ptr_eq(
        &a,
        &manager.clone().workspace_mcp_auth_context(first)
    ));
    assert!(!Arc::ptr_eq(&a, &b));
    manager.set_workspace_mcp_bearer(first, "service", url, env, Some("one".into()));
    assert_eq!(a.mcp_bearer("service", url, env).as_deref(), Some("one"));
    assert_eq!(a.env(env), manager.mcp_auth_context().env(env));
    assert_eq!(a.mcp_bearer("other", url, env), None);
    assert_eq!(a.mcp_bearer("service", url, "OTHER"), None);
    assert_eq!(
        a.mcp_bearer("service", "https://example.invalid/other", env),
        None
    );
    assert_eq!(b.mcp_bearer("service", url, env), None);
    manager.set_workspace_mcp_bearer(first, "service", url, "NEW", Some("new".into()));
    assert_eq!(a.mcp_bearer("service", url, env), None);
    assert_eq!(a.mcp_bearer("service", url, "NEW").as_deref(), Some("new"));
    assert!(manager.set_workspace_mcp_bearer(first, "service", "", "", None));
    assert_eq!(a.mcp_bearer("service", url, "NEW"), None);
    for workspace in [first, second] {
        manager.set_workspace_mcp_bearer(workspace, "service", url, env, Some("grant".into()));
        manager.set_workspace_mcp_bearer(workspace, "other", url, env, Some("keep".into()));
    }
    manager.clone().clear_global_mcp_bearers("service");
    for context in [&a, &b] {
        assert_eq!(context.mcp_bearer("service", url, env), None);
        assert_eq!(
            context.mcp_bearer("other", url, env).as_deref(),
            Some("keep")
        );
    }
    let mut acp = manager.clone();
    acp.host_profile = crate::core::engine::EngineHostProfile::Acp;
    assert!(!acp.set_workspace_mcp_bearer(first, "service", url, env, Some("no".into())));
    assert!(Arc::ptr_eq(
        &acp.workspace_mcp_auth_context(first),
        &manager.mcp_auth_context()
    ));
    assert!(!acp.set_workspace_mcp_bearer(first, "other", "", "", None));
    assert_eq!(a.mcp_bearer("other", url, env), None);
    let mut config = manager.read_config().clone();
    config.runtime_chat_isolated = true;
    manager.reload_config(config).await?;
    assert_eq!(b.mcp_bearer("other", url, env), None);
    assert!(!manager.set_workspace_mcp_bearer(first, "service", url, env, Some("no".into())));
    assert!(Arc::ptr_eq(
        &manager.workspace_mcp_auth_context(first),
        &manager.mcp_auth_context()
    ));
    Ok(())
}
