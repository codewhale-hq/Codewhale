use super::*;

pub(super) async fn list_mcp_tools(
    State(state): State<RuntimeApiState>,
    Query(query): Query<McpToolsQuery>,
) -> Result<Json<McpToolsResponse>, ApiError> {
    // An explicit connection request must not inherit the tool dispatcher's
    // best-effort reload behavior: unreadable/revoked sources fail closed.
    let fresh_config = if query.connect {
        Some(mcp_management_config(&state)?.0)
    } else {
        None
    };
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
    if let (Some(config), Some(server)) = (&fresh_config, query.server.as_deref())
        && !pool.config_matches(config)
        && pool.can_refresh_reviewed_plugin(config, server)
    {
        let current = state.clone();
        #[cfg(any(test, feature = "test-support"))]
        let env_ticket = codewhale_engine::test_support::env_scope_ticket();
        let (mut rebuilt, policy) = codewhale_runtime::runtime_control::owner_work(move || {
            #[cfg(any(test, feature = "test-support"))]
            let _membership = codewhale_engine::test_support::join_env_scope(env_ticket);
            load_mcp_management_pool(&current)
        })
        .await
        .map_err(|error| ApiError::internal(error.to_string()))?;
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
    if fresh_config
        .as_ref()
        .is_some_and(|config| !pool.config_matches(config))
    {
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
            match pool.get_or_connect(server).await {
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

        if let Some(filter) = query.server.as_deref()
            && server != filter
        {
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
