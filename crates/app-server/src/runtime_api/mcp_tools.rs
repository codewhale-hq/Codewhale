use super::*;

async fn current_pool(state: &RuntimeApiState) -> Result<(McpPool, Value), ApiError> {
    let current = state.clone();
    #[cfg(any(test, feature = "test-support"))]
    let env_ticket = codewhale_engine::test_support::env_scope_ticket();
    let (rebuilt, policy) = codewhale_runtime::runtime_control::owner_work(move || {
        #[cfg(any(test, feature = "test-support"))]
        let _membership = codewhale_engine::test_support::join_env_scope(env_ticket);
        load_mcp_management_pool(&current)
    })
    .await
    .map_err(|error| ApiError::internal(error.to_string()))?;
    Ok((rebuilt, policy))
}

pub(super) async fn checked_global_config(
    state: &RuntimeApiState,
    pool: &mut McpPool,
    headers: &axum::http::HeaderMap,
    server: &str,
) -> Result<codewhale_mcp::config::McpConfig, ApiError> {
    let expected = mcp_expected_revision(headers)?;
    let ((config, origins), revision) = mcp_management_snapshot(state.clone()).await?;
    state
        .workspace_scope
        .validate()
        .await
        .map_err(|_| ApiError::conflict("selected workspace identity changed"))?;
    let dynamic = pool.dynamic_servers.read().contains_key(server);
    if revision != expected
        || origins.get(server) != Some(&"global")
        || !config
            .servers
            .get(server)
            .is_some_and(|entry| entry.is_enabled())
        || dynamic
        || pool.backend() != state.config.read().mcp_backend()
        || *state.workspace_scope.mcp_policy.lock() != mcp_pool_policy(&state.config.read())
    {
        return Err(ApiError::conflict(
            "MCP configuration changed; review the current connector",
        ));
    }
    if !pool.config_matches(&config) {
        let (rebuilt, policy) = current_pool(state).await?;
        state
            .workspace_scope
            .validate()
            .await
            .map_err(|_| ApiError::conflict("selected workspace identity changed"))?;
        if !rebuilt.config_matches(&config)
            || rebuilt.backend() != pool.backend()
            || rebuilt.backend() != state.config.read().mcp_backend()
            || policy != *state.workspace_scope.mcp_policy.lock()
            || policy != mcp_pool_policy(&state.config.read())
            || !pool.admit_global_additions(&rebuilt, &origins)
        {
            return Err(ApiError::conflict(
                "MCP configuration changed; review the current connector",
            ));
        }
    }
    Ok(config)
}

pub(super) async fn list_mcp_tools(
    State(state): State<RuntimeApiState>,
    Query(query): Query<McpToolsQuery>,
    headers: axum::http::HeaderMap,
) -> Result<Json<McpToolsResponse>, ApiError> {
    let pinned = headers.contains_key(header::IF_MATCH);
    if pinned && (!query.connect || query.server.is_none()) {
        return Err(ApiError::bad_request(
            "A connector revision requires one named connection",
        ));
    }
    let Some(pool_handle) = mcp_pool_handle(&state, query.connect).await? else {
        return Ok(Json(McpToolsResponse {
            tools: Vec::new(),
            connections: Vec::new(),
        }));
    };
    let mut pool = pool_handle.lock().await;
    state
        .workspace_scope
        .validate()
        .await
        .map_err(|_| ApiError::conflict("selected workspace identity changed"))?;
    let config = if let Some(server) = query.server.as_deref().filter(|_| pinned) {
        checked_global_config(&state, &mut pool, &headers, server).await?
    } else {
        let ((config, _), _) = mcp_management_snapshot(state.clone()).await?;
        config
    };
    state
        .workspace_scope
        .validate()
        .await
        .map_err(|_| ApiError::conflict("selected workspace identity changed"))?;
    let config = &config;
    if query.connect
        && let Some(server) = query.server.as_deref()
        && !pool.config_matches(config)
        && pool.can_refresh_reviewed_plugin(config, server)
    {
        let (mut rebuilt, policy) = current_pool(&state).await?;
        if rebuilt.config_matches(config)
            && rebuilt.backend() == pool.backend()
            && rebuilt.backend() == state.config.read().mcp_backend()
            && rebuilt.config_sources_unchanged()
            && Arc::ptr_eq(&pool.dynamic_servers, &rebuilt.dynamic_servers)
            && pool.can_refresh_reviewed_plugin(config, server)
            && policy == *state.workspace_scope.mcp_policy.lock()
            && policy == mcp_pool_policy(&state.config.read())
        {
            rebuilt.adopt_handoff(pool.retire_for_handoff());
            *pool = rebuilt;
            state
                .workspace_scope
                .validate()
                .await
                .map_err(|_| ApiError::conflict("selected workspace identity changed"))?;
        }
    }
    if query.connect && !pool.config_matches(config) {
        let error =
            anyhow::anyhow!("MCP configuration changed; reload it before connecting this server");
        let names = query
            .server
            .clone()
            .map(|name| vec![name])
            .unwrap_or_else(|| pool.server_names());
        return Ok(Json(McpToolsResponse {
            tools: Vec::new(),
            connections: names
                .iter()
                .map(|name| mcp_connection_outcome(&pool, name, Some(&error)))
                .collect(),
        }));
    }
    let errors = if query.connect {
        if let Some(server) = query.server.as_deref() {
            match pool.connect_against_snapshot(server, config).await {
                Ok(_) => Vec::new(),
                Err(error) => vec![(server.to_owned(), error)],
            }
        } else {
            pool.connect_all().await
        }
    } else {
        Vec::new()
    };
    let mut names = query
        .server
        .clone()
        .map(|name| vec![name])
        .unwrap_or_else(|| pool.server_names());
    for (server, _) in &errors {
        if !names.contains(server) {
            names.push(server.clone());
        }
    }
    names.retain(|name| pool.server_matches_snapshot(config, name));
    names.sort();
    let connections = names
        .iter()
        .map(|name| {
            mcp_connection_outcome(
                &pool,
                name,
                errors
                    .iter()
                    .find(|(server, _)| server == name)
                    .map(|(_, error)| error),
            )
        })
        .collect();

    let mut tools = Vec::new();
    for (prefixed_name, tool) in pool.all_tools() {
        let Ok((server, name)) = pool.parse_prefixed_name(&prefixed_name) else {
            continue;
        };

        if !names.contains(&server) {
            continue;
        }

        tools.push(McpToolEntry {
            server: server.to_string(),
            name: name.to_string(),
            prefixed_name,
            description: tool.description.clone(),
            input_schema: tool.input_schema.clone(),
            ui: tool.ui_meta(),
        });
    }

    tools.sort_by(|a, b| a.server.cmp(&b.server).then_with(|| a.name.cmp(&b.name)));

    Ok(Json(McpToolsResponse { tools, connections }))
}
