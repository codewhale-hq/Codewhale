use codewhale_models::Tool;

/// The MCP contribution to one tool-catalog build.
#[derive(Debug, Clone)]
pub enum McpToolState {
    /// MCP is off for this session; a turn would send no MCP tools.
    Disabled,
    /// The exact MCP tool set the next request would carry.
    Live {
        tools: Vec<Tool>,
        server_count: usize,
    },
    /// The exact set is not knowable without connecting, which an inspection
    /// must not do.
    Unavailable { reason: McpUnavailable },
}

impl McpToolState {
    pub fn tools(&self) -> &[Tool] {
        match self {
            Self::Live { tools, .. } => tools,
            Self::Disabled | Self::Unavailable { .. } => &[],
        }
    }

    /// Connected server count, or `None` when the state is unavailable.
    pub fn server_count(&self) -> Option<usize> {
        match self {
            Self::Disabled => Some(0),
            Self::Live { server_count, .. } => Some(*server_count),
            Self::Unavailable { .. } => None,
        }
    }
}

/// Why a passive MCP snapshot could not describe the next turn exactly.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum McpUnavailable {
    /// No pool exists yet: the first turn of the session would create and
    /// connect one.
    PoolNotStarted,
    /// An MCP config source changed since the pool last read it, so the next
    /// turn would reload before connecting.
    ConfigChangedSinceConnect,
    /// Some enabled servers are configured but not connected.
    ServersNotConnected { pending: usize },
}

impl McpUnavailable {
    /// Short, path-free explanation for the manifest.
    pub fn label(self) -> String {
        match self {
            Self::PoolNotStarted => {
                "MCP is enabled but no server has been connected in this session yet".to_string()
            }
            Self::ConfigChangedSinceConnect => {
                "an MCP configuration source changed since the last connect".to_string()
            }
            Self::ServersNotConnected { pending } => {
                format!("{pending} enabled MCP server(s) are not connected yet")
            }
        }
    }
}
