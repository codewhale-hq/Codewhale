pub const REQUEST_USER_INPUT_NAME: &str = "request_user_input";

pub const TOOL_SEARCH_NAME: &str = "tool_search";

pub const PRUNE_CONTEXT_NAME: &str = "prune_context";

pub const SELF_COMPACT_TOOL_NAME: &str = "self_compact";

pub const TERMINAL_RUN_NAME: &str = "terminal_run";
pub const TERMINAL_SEND_NAME: &str = "terminal_send";
pub const TERMINAL_WAIT_NAME: &str = "terminal_wait";
pub const TERMINAL_CANCEL_NAME: &str = "terminal_cancel";
pub const TERMINAL_RESET_NAME: &str = "terminal_reset";

pub fn is_tool_search_tool(name: &str) -> bool {
    name == TOOL_SEARCH_NAME
}

pub const REQUEST_PLUGIN_INSTALL_NAME: &str = "request_plugin_install";

pub const INTERACTIVE_TOOL_NAMES: &[&str] = &[REQUEST_USER_INPUT_NAME, REQUEST_PLUGIN_INSTALL_NAME];

pub fn is_interactive_tool(name: &str) -> bool {
    INTERACTIVE_TOOL_NAMES
        .iter()
        .any(|interactive| interactive.eq_ignore_ascii_case(name))
}

pub fn explicit_scope_names(scope: Option<&[String]>, name: &str) -> bool {
    scope.is_some_and(|tools| {
        tools
            .iter()
            .any(|tool| tool.trim().eq_ignore_ascii_case(name))
    })
}

pub fn ungranted_interactive_tools(scope: Option<&[String]>) -> Vec<String> {
    INTERACTIVE_TOOL_NAMES
        .iter()
        .filter(|name| !explicit_scope_names(scope, name))
        .map(|name| (*name).to_string())
        .collect()
}

/// Sentinel phrase the TUI matches on to recognise a current-format truncated
/// preview. It must stay a literal substring of every footer variant.
pub const SPILLOVER_RECOVERY_HINT: &str = "omitted range recovery:";
