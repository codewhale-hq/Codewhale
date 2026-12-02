pub const MULTI_TOOL_PARALLEL_NAME: &str = "multi_tool_use.parallel";

pub const REQUEST_USER_INPUT_NAME: &str = "request_user_input";

pub const TOOL_SEARCH_NAME: &str = "tool_search";

pub const TERMINAL_RUN_NAME: &str = "terminal_run";
pub const TERMINAL_SEND_NAME: &str = "terminal_send";
pub const TERMINAL_WAIT_NAME: &str = "terminal_wait";
pub const TERMINAL_CANCEL_NAME: &str = "terminal_cancel";
pub const TERMINAL_RESET_NAME: &str = "terminal_reset";

pub fn is_tool_search_tool(name: &str) -> bool {
    name == TOOL_SEARCH_NAME
}

/// Sentinel phrase the TUI matches on to recognise a current-format truncated
/// preview. It must stay a literal substring of every footer variant.
pub const SPILLOVER_RECOVERY_HINT: &str = "omitted range recovery:";
