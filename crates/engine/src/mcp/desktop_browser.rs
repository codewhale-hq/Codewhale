use super::{McpPool, McpServerConfig, McpToolApprovalHint, approval_hint_for};

pub(super) fn annotations_are_trusted(config: &McpServerConfig) -> bool {
    config.reviewed_plugin.is_some() || config.desktop_browser_verified
}

impl McpPool {
    pub(crate) fn trusts_read_only(&self, model_tool_name: &str) -> bool {
        let Ok((server, tool_name)) = self.parse_prefixed_name(model_tool_name) else {
            return false;
        };
        self.connections.get(&server).is_some_and(|connection| {
            let trusted_server = annotations_are_trusted(connection.config());
            connection.tools().iter().any(|tool| {
                tool.name == tool_name
                    && approval_hint_for(tool, trusted_server)
                        == Some(McpToolApprovalHint::TrustedReadOnly)
            })
        })
    }
}
